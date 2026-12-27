//! Draws interface components.

use crate::{
    Art, Local,
    icons::{Models, Style},
    local::{Aim, Area, Frame, Slot},
    special,
};
use lc_cache::{
    Assets,
    interface::{Button, Child, Colours, Component, Font, Kind},
};
use lc_client::{Game, Item, ModelRef, Overrides};
use lc_render::{Canvas, Clip, ObjectView, cos, sin};
use std::{borrow::Cow, collections::HashMap};

const TRACK: u32 = 0x23201b;
const GRIP: u32 = 0x4d4233;
const GRIP_LIGHT: u32 = 0x766654;
const GRIP_DARK: u32 = 0x332d25;

/// Slots up to here can have their own offset and picture.
const FANCY_SLOTS: usize = 20;
pub(crate) const SLOT: i32 = 32;

pub(crate) struct Painter<'a> {
    pub canvas: &'a mut Canvas,
    pub art: &'a Art,
    pub models: &'a mut Models,
    pub assets: &'a Assets,
    pub game: &'a Game,
    pub local: &'a Local,
    pub area: Area,
    pub cycle: i64,
    /// Cycles since the last frame.
    pub elapsed: i32,
    /// A layer to scroll because an item is dragged past its edge, and by how much.
    pub nudge: Option<(u16, i32)>,
}

/// A component with what the server changed about it.
#[derive(Clone, Copy)]
pub(crate) struct Part<'a> {
    pub id: u16,
    pub component: &'a Component,
    pub changes: Option<&'a Overrides>,
}

impl<'a> Part<'a> {
    pub fn new(assets: &'a Assets, game: &'a Game, id: u16) -> Option<Self> {
        Some(Part { id, component: assets.interfaces.get(id)?, changes: game.ui.overrides.get(&id) })
    }

    pub fn hidden(&self) -> bool {
        let stored = matches!(self.component.kind, Kind::Layer { hide: true, .. });
        self.changes.and_then(|c| c.hide).unwrap_or(stored)
    }

    /// Height of the contents and how far down they are scrolled.
    pub fn scroll(&self, game: &Game) -> (i32, i32) {
        let Kind::Layer { scroll_height, .. } = self.component.kind else { return (0, 0) };
        let height = special::scroll_height(game, self.component, scroll_height);
        let position = self.changes.and_then(|c| c.scroll).unwrap_or(0);
        (height, position.min(height - self.component.height).max(0))
    }

    /// Where a child of a layer at `origin` goes.
    pub fn place(&self, child: &Child, origin: (i32, i32)) -> (i32, i32) {
        let moved = self.changes.and_then(|c| c.position).unwrap_or((0, 0));
        (origin.0 + child.x as i32 + moved.0, origin.1 + child.y as i32 + moved.1)
    }

    pub fn colours(&self) -> Option<Colours> {
        match self.component.kind {
            Kind::Rect { colours, .. } | Kind::Text { colours, .. } => {
                Some(Colours { normal: self.changes.and_then(|c| c.colour).unwrap_or(colours.normal), ..colours })
            }
            _ => None,
        }
    }
}

/// Top left corner of an inventory slot of a component at `origin`.
pub(crate) fn slot_place(c: &Component, slot: usize, origin: (i32, i32)) -> (i32, i32) {
    let Kind::Inv { margin, backgrounds, .. } = &c.kind else { return origin };
    let (col, row) = (slot as i32 % c.width.max(1), slot as i32 / c.width.max(1));
    let offset = backgrounds.iter().find(|b| b.slot as usize == slot).map_or((0, 0), |b| (b.x, b.y));
    (origin.0 + col * (margin.0 + SLOT) + offset.0, origin.1 + row * (margin.1 + SLOT) + offset.1)
}

/// The sequence that a model component plays.
fn sequence(part: &Part, active: bool) -> i32 {
    match part.component.kind {
        Kind::Model { active_anim, .. } if active => active_anim,
        Kind::Model { anim, .. } => part.changes.and_then(|c| c.anim).unwrap_or(anim),
        _ => -1,
    }
}

/// A count as it is written on an item.
pub(crate) fn short_count(count: i32) -> String {
    match count {
        ..100_000 => count.to_string(),
        100_000..10_000_000 => format!("{}K", count / 1_000),
        _ => format!("{}M", count / 1_000_000),
    }
}

/// A count as it is written in a list, in full and rounded.
pub(crate) fn long_count(count: i32) -> String {
    let mut s = count.to_string();
    let mut i = s.len() as i32 - 3;
    while i > 0 {
        s.insert(i as usize, ',');
        i -= 3;
    }
    match s.len() {
        9.. => format!(" @gre@{} million @whi@({s})", &s[..s.len() - 8]),
        5.. => format!(" @cya@{}K @whi@({s})", &s[..s.len() - 4]),
        _ => format!(" {s}"),
    }
}

/// Puts script values into a text.
fn fill_in<'a>(game: &Game, assets: &Assets, component: &Component, text: Cow<'a, str>) -> Cow<'a, str> {
    if !text.contains('%') {
        return text;
    }
    let mut text = text.into_owned();
    for (i, mark) in ["%1", "%2", "%3", "%4", "%5"].into_iter().enumerate() {
        if text.contains(mark) {
            let value = game.component_value(&assets.config, component, i);
            text = text.replace(mark, &if value < 999_999_999 { value.to_string() } else { "*".into() });
        }
    }
    text.into()
}

impl<'a> Painter<'a> {
    /// Draws an open interface at the top left of the canvas.
    pub fn root(&mut self, id: u16) {
        if let Some(part) = Part::new(self.assets, self.game, id) {
            self.layer(part, (0, 0), 0);
        }
    }

    fn is_over(&self, id: u16) -> bool {
        self.local.over.contains(&Some(id))
    }

    fn is_active(&self, part: Part) -> bool {
        self.game.is_component_active(&self.assets.config, part.component)
    }

    fn layer(&mut self, part: Part<'a>, (x, y): (i32, i32), scroll: i32) {
        if part.hidden() && !self.is_over(part.id) {
            return;
        }
        let outer = self.canvas.clip();
        let (w, h) = (part.component.width, part.component.height);
        self.canvas.set_clip(x, y, x + w, y + h);
        for child in part.component.children() {
            let Some(inner) = Part::new(self.assets, self.game, child.id) else { continue };
            let at = inner.place(child, (x, y - scroll));
            match &inner.component.kind {
                Kind::Layer { .. } => {
                    let (height, position) = inner.scroll(self.game);
                    self.layer(inner, at, position);
                    if height > inner.component.height {
                        self.scrollbar(at.0 + inner.component.width, at.1, position, height, inner.component.height);
                    }
                }
                Kind::Unused => {}
                Kind::Inv { .. } => self.inventory(inner, at, part),
                Kind::Rect { fill, .. } => self.rect(inner, at, *fill),
                Kind::Text { font, .. } => self.text(inner, at, *font),
                Kind::Graphic { .. } => self.graphic(inner, at),
                Kind::Model { .. } => self.model(inner, at),
                Kind::InvText { font, colour, margin, .. } => self.item_list(inner, at, *font, *colour, *margin),
            }
        }
        let Clip { x0, y0, x1, y1 } = outer;
        self.canvas.set_clip(x0, y0, x1, y1);
    }

    pub fn scrollbar(&mut self, x: i32, y: i32, position: i32, content: i32, height: i32) {
        let canvas = &mut *self.canvas;
        self.art.scroll_arrows[0].draw(canvas, x, y);
        self.art.scroll_arrows[1].draw(canvas, x, y + height - 16);
        canvas.fill_rect(x, y + 16, 16, height - 32, TRACK);
        let size = ((height - 32) * height / content.max(1)).max(8);
        let top = y + 16 + (height - size - 32) * position / (content - height).max(1);
        canvas.fill_rect(x, top, 16, size, GRIP);
        canvas.vline(x, top, size, GRIP_LIGHT);
        canvas.vline(x + 1, top, size, GRIP_LIGHT);
        canvas.hline(x, top, 16, GRIP_LIGHT);
        canvas.hline(x, top + 1, 16, GRIP_LIGHT);
        canvas.vline(x + 15, top, size, GRIP_DARK);
        canvas.vline(x + 14, top + 1, size - 1, GRIP_DARK);
        canvas.hline(x, top + size - 1, 16, GRIP_DARK);
        canvas.hline(x + 1, top + size - 2, 15, GRIP_DARK);
    }

    fn inventory(&mut self, part: Part, origin: (i32, i32), parent: Part) {
        let items = self.game.ui.inventory(part.id);
        for slot in 0..part.component.slots() {
            let at = slot_place(part.component, slot, origin);
            match items.get(slot).copied().flatten() {
                Some(item) => self.item(Slot { component: part.id, slot: slot as u16 }, item, at, parent),
                None if slot < FANCY_SLOTS => {
                    if let Some(picture) = self.art.empty_slot(part.id, slot as u8) {
                        picture.draw(self.canvas, at.0, at.1);
                    }
                }
                None => {}
            }
        }
    }

    fn item(&mut self, slot: Slot, item: Item, (x, y): (i32, i32), parent: Part) {
        let clip = self.canvas.clip();
        let drag = self.local.drag.filter(|d| d.from == slot);
        let visible = x > clip.x0 - SLOT && x < clip.x1 && y > clip.y0 - SLOT && y < clip.y1;
        if !visible && drag.is_none() {
            return;
        }
        let selected = matches!(&self.local.aim, Aim::Item { slot: s, .. } if *s == slot);
        let style = if selected { Style::Selected } else { Style::Shadow };
        let Some(icon) = self.models.icon(&self.assets.config, item.id, item.count, style) else { return };
        let (mut dx, mut dy) = (0, 0);
        if let Some(drag) = drag {
            if drag.cycles >= 5 {
                let still = |d: i32| if (-4..5).contains(&d) { 0 } else { d };
                (dx, dy) = (still(self.local.mouse.0 - drag.grab.0), still(self.local.mouse.1 - drag.grab.1));
            }
            icon.sprite.draw_trans(self.canvas, x + dx, y + dy, 128);
            self.nudge(parent, y + dy, clip);
        } else if self.local.pressed.is_some_and(|p| p.0 == slot) {
            icon.sprite.draw_trans(self.canvas, x, y, 128);
        } else {
            icon.sprite.draw(self.canvas, x, y);
        }
        if icon.stackable || item.count != 1 {
            let count = short_count(item.count);
            let font = &self.art.fonts[0];
            font.draw(self.canvas, &count, x + dx + 1, y + dy + 10, 0);
            font.draw(self.canvas, &count, x + dx, y + dy + 9, 0xffff00);
        }
    }

    /// Scrolls the layer under an item that is held past its upper or lower edge.
    fn nudge(&mut self, layer: Part, y: i32, clip: Clip) {
        let (height, position) = layer.scroll(self.game);
        let left = height - layer.component.height - position;
        let step = |distance: i32| (distance * self.elapsed / 3).min(self.elapsed * 10);
        if y < clip.y0 && position > 0 {
            self.nudge = Some((layer.id, -step(clip.y0 - y).min(position)));
        } else if y + SLOT > clip.y1 && left > 0 {
            self.nudge = Some((layer.id, step(y + SLOT - clip.y1).min(left)));
        }
    }

    fn colour(&self, part: Part, colours: Colours, active: bool) -> u32 {
        let (plain, over) = if active { (colours.active, colours.active_over) } else { (colours.normal, colours.over) };
        (if over != 0 && self.is_over(part.id) { over } else { plain }) as u32 & 0xffffff
    }

    fn rect(&mut self, part: Part, (x, y): (i32, i32), fill: bool) {
        let Some(colours) = part.colours() else { return };
        let rgb = self.colour(part, colours, self.is_active(part));
        let (w, h) = (part.component.width, part.component.height);
        let alpha = 256 - (part.component.trans & 0xff) as u32;
        match (part.component.trans, fill) {
            (0, true) => self.canvas.fill_rect(x, y, w, h, rgb),
            (0, false) => self.canvas.draw_rect(x, y, w, h, rgb),
            (_, true) => self.canvas.fill_rect_trans(x, y, w, h, rgb, alpha),
            (_, false) => self.canvas.draw_rect_trans(x, y, w, h, rgb, alpha),
        }
    }

    fn text(&mut self, part: Part<'a>, (x, y): (i32, i32), style: Font) {
        let c = part.component;
        let (Some(mut colours), Kind::Text { text: stored, active_text, .. }) = (part.colours(), &c.kind) else { return };
        let mut text = Cow::from(part.changes.and_then(|c| c.text.as_deref()).unwrap_or(stored));
        if let Some((own, colour)) = special::text(self.game, self.local, self.cycle, c.clientcode) {
            text = own;
            colours.normal = colour.map_or(colours.normal, |c| c as i32);
        }
        let active = self.is_active(part);
        let mut rgb = self.colour(part, colours, active);
        if active && !active_text.is_empty() {
            text = (&**active_text).into();
        }
        if c.button == Button::Continue && self.game.ui.resumed {
            text = "Please wait...".into();
            rgb = colours.normal as u32 & 0xffffff;
        }
        if self.area == Area::Chat {
            // These would be hard to read on parchment.
            rgb = match rgb {
                0xffff00 => 0x0000ff,
                0x00c000 => 0xffffff,
                other => other,
            };
        }
        let font = &self.art.fonts[style.id as usize & 3];
        let text = fill_in(self.game, self.assets, c, text);
        for (i, line) in text.split("\\n").enumerate() {
            let y = y + (i as i32 + 1) * font.height;
            if style.centre {
                font.draw_tagged_centred(self.canvas, line, x + c.width / 2, y, rgb, style.shadow);
            } else {
                font.draw_tagged(self.canvas, line, x, y, rgb, style.shadow);
            }
        }
    }

    fn graphic(&mut self, part: Part, (x, y): (i32, i32)) {
        let female = self.local.design.as_ref().is_some_and(|d| d.female);
        let active = match part.component.clientcode {
            special::SWITCH_TO_MALE => !female,
            special::SWITCH_TO_FEMALE => female,
            _ => self.is_active(part),
        };
        if let Some(picture) = self.art.picture(part.id, active) {
            picture.draw(self.canvas, x, y);
        }
    }

    fn model(&mut self, part: Part, (x, y): (i32, i32)) {
        let c = part.component;
        let Kind::Model { model, active_model, mut zoom, mut xan, mut yan, .. } = c.kind else { return };
        let config = &self.assets.config;
        let active = self.is_active(part);
        let stored = |id: i32| if id == -1 { ModelRef::None } else { ModelRef::Model(id as u16) };
        let changed = part.changes.and_then(|c| c.model);
        // Showing an object also turns the component the way the object's icon is turned.
        if let Some(ModelRef::Object { id, zoom: percent }) = changed
            && let Some(kind) = config.objs.get(id as usize)
        {
            (xan, yan, zoom) = (kind.xan2d, kind.yan2d, kind.zoom2d * 100 / percent.max(1));
        }
        let shown = if active { stored(active_model) } else { changed.unwrap_or(stored(model)) };
        let frame = self.local.frames.get(&part.id).map_or(0, |f| f.index);
        let frames = config.seqs.get(sequence(&part, active) as usize).and_then(|s| s.frames.get(frame as usize));
        let frames = frames.map_or((-1, -1), |f| (f.frame, f.iframe));
        let design = self.local.design.as_ref().filter(|_| c.clientcode == special::DESIGN_PREVIEW);
        if design.is_some() {
            xan = 150;
            yan = ((self.cycle as f64 / 40.0).sin() * 256.0) as i32 & 0x7ff;
        }
        let Some(figure) = self.models.figure(config, self.game, shown, design, frames) else { return };
        let view = ObjectView {
            pitch: 0,
            yaw: yan,
            roll: 0,
            eye_pitch: xan,
            at: [0, sin(xan).wrapping_mul(zoom) >> 16, cos(xan).wrapping_mul(zoom) >> 16],
        };
        self.models.draw(self.canvas, &figure, view, (x + c.width / 2, y + c.height / 2));
    }

    fn item_list(&mut self, part: Part, (x, y): (i32, i32), style: Font, colour: i32, margin: (i32, i32)) {
        let c = part.component;
        let font = &self.art.fonts[style.id as usize & 3];
        for (slot, item) in self.game.ui.inventory(part.id).iter().enumerate().take(c.slots()) {
            let Some(item) = item else { continue };
            let Some(kind) = self.assets.config.objs.get(item.id as usize) else { continue };
            let mut text = Cow::from(kind.name.as_deref().unwrap_or("null"));
            if kind.stackable || item.count != 1 {
                text = format!("{text} x{}", long_count(item.count)).into();
            }
            let (col, row) = (slot as i32 % c.width, slot as i32 / c.width);
            let (x, y) = (x + col * (margin.0 + 115), y + row * (margin.1 + 12));
            let rgb = colour as u32 & 0xffffff;
            if style.centre {
                font.draw_tagged_centred(self.canvas, &text, x + c.width / 2, y, rgb, style.shadow);
            } else {
                font.draw_tagged(self.canvas, &text, x, y, rgb, style.shadow);
            }
        }
    }
}

/// Moves on the animated models of an open interface.
pub(crate) fn animate(assets: &Assets, game: &Game, frames: &mut HashMap<u16, Frame>, id: u16, elapsed: i32) {
    let Some(c) = assets.interfaces.get(id) else { return };
    for child in c.children().iter().filter(|c| c.id != id) {
        let Some(part) = Part::new(assets, game, child.id) else { continue };
        if let Kind::Layer { .. } = part.component.kind {
            animate(assets, game, frames, child.id, elapsed);
            continue;
        }
        let active = game.is_component_active(&assets.config, part.component);
        let Some(seq) = assets.config.seqs.get(sequence(&part, active) as usize) else { continue };
        let count = seq.frames.len() as i32;
        if count == 0 {
            continue;
        }
        let delay = |i: i32| seq.frames.get(i as usize).map_or(1, |f| f.delay);
        let frame = frames.entry(child.id).or_default();
        frame.cycle += elapsed;
        while frame.cycle > delay(frame.index) {
            frame.cycle -= delay(frame.index) + 1;
            frame.index += 1;
            if frame.index >= count {
                frame.index -= seq.loops;
                if !(0..count).contains(&frame.index) {
                    frame.index = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{long_count, short_count};

    #[test]
    fn counts() {
        assert_eq!([99_999, 100_000, 9_999_999, 10_000_000].map(short_count), ["99999", "100K", "9999K", "10M"]);
        assert_eq!(
            [5, 1_234, 123_456, 12_345_678].map(long_count),
            [" 5", " @cya@1K @whi@(1,234)", " @cya@123K @whi@(123,456)", " @gre@12 million @whi@(12,345,678)"]
        );
    }
}
