//! Pictures of items, drawn from their models once and then kept.

use lc_cache::config::{Configs, ObjType};
use lc_client::{Design, Game, ModelRef};
use lc_render::{Canvas, Figure, Model, ObjectView, Outfit, Palette, RenderAssets, Renderer, Sprite, cos, sin};
use std::{collections::HashMap, rc::Rc, sync::Arc};

const SIZE: usize = 32;
/// Enough for a full bank. Beyond it everything is drawn anew.
const KEPT: usize = 512;

const EDGE: u32 = 1;
const SHADOW: u32 = 0x302020;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Style {
    Shadow,
    /// White edges around the item that is about to be used.
    Selected,
    /// Larger and without a shadow, for the picture on a bank note.
    Noted,
}

pub(crate) struct Icon {
    pub sprite: Sprite,
    /// Whether it shows a count even for a single one.
    pub stackable: bool,
}

/// Draws models for one view.
pub(crate) struct Models {
    pub assets: Arc<RenderAssets>,
    pub palette: Arc<Palette>,
    pub renderer: Renderer,
    icons: HashMap<(u16, Style), Rc<Icon>>,
}

/// The object whose looks a stack takes on.
fn shown(config: &Configs, id: u16, count: i32) -> Option<(u16, &ObjType)> {
    let kind = config.objs.get(id as usize)?;
    match kind.count_obj.iter().rev().find(|c| count > 1 && c.1 != 0 && count >= c.1 as i32) {
        Some(&(other, _)) => Some((other, config.objs.get(other as usize)?)),
        None => Some((id, kind)),
    }
}

impl Models {
    pub fn new(assets: Arc<RenderAssets>, palette: Arc<Palette>) -> Self {
        Models { assets, palette, renderer: Renderer::default(), icons: HashMap::new() }
    }

    pub fn set_palette(&mut self, palette: &Arc<Palette>) {
        if !Arc::ptr_eq(&self.palette, palette) {
            self.palette = palette.clone();
            self.icons.clear();
        }
    }

    /// `None` while the model is on its way.
    pub fn icon(&mut self, config: &Configs, id: u16, count: i32, style: Style) -> Option<Rc<Icon>> {
        let (id, kind) = shown(config, id, count)?;
        if let Some(icon) = self.icons.get(&(id, style)) {
            return Some(icon.clone());
        }
        let model = self.assets.obj(config, id, 1)?;
        let noted = if kind.certtemplate != -1 && style != Style::Noted {
            Some(self.icon(config, kind.certlink as u16, 10, Style::Noted)?)
        } else {
            None
        };
        let zoom = match style {
            Style::Shadow => kind.zoom2d,
            Style::Selected => (kind.zoom2d as f64 * 1.04) as i32,
            Style::Noted => (kind.zoom2d as f64 * 1.5) as i32,
        };
        let view = ObjectView {
            pitch: 0,
            yaw: kind.yan2d,
            roll: kind.zan2d,
            eye_pitch: kind.xan2d,
            at: [
                kind.xof2d,
                (sin(kind.xan2d).wrapping_mul(zoom) >> 16) + model.bounds().above / 2 + kind.yof2d,
                (cos(kind.xan2d).wrapping_mul(zoom) >> 16) + kind.yof2d,
            ],
        };
        let mut canvas = Canvas::new(SIZE, SIZE);
        self.renderer.pen.smooth = true;
        self.renderer.draw_object(&mut canvas, &self.palette, &model, view);
        self.renderer.pen.smooth = false;
        let mut pixels = canvas.into_pixels();
        trace(&mut pixels, |p| p > EDGE, EDGE);
        match style {
            Style::Shadow => shade(&mut pixels),
            Style::Selected => trace(&mut pixels, |p| p == EDGE, 0xffffff),
            Style::Noted => {}
        }
        if let Some(noted) = noted {
            for (p, &n) in pixels.iter_mut().zip(&noted.sprite.pixels) {
                *p = if n == 0 { *p } else { n };
            }
        }
        let icon = Rc::new(Icon { sprite: Sprite::new(SIZE, SIZE, pixels)?, stackable: kind.stackable });
        if self.icons.len() >= KEPT {
            self.icons.clear();
        }
        self.icons.insert((id, style), icon.clone());
        Some(icon)
    }
}

impl Models {
    /// The model that a component shows. `None` if there is nothing, or not yet.
    pub fn figure(&self, config: &Configs, game: &Game, shown: ModelRef, design: Option<&Design>, frames: (i32, i32)) -> Option<Arc<Model>> {
        let own = game.me.appearance.as_ref();
        let figure = match shown {
            _ if design.is_some() => {
                let design = design?;
                let parts = design.parts.map(|p| (p != 255).then_some(p as u16));
                Figure::Design { parts, colours: design.colours, ready_anim: own?.anims.ready }
            }
            ModelRef::None => return None,
            ModelRef::Model(id) => Figure::Model(id),
            ModelRef::NpcHead(id) => Figure::NpcHead(id),
            ModelRef::Object { id, .. } => Figure::Object(id),
            ModelRef::OwnHead => match own? {
                a if a.transmog.is_some() => Figure::NpcHead(a.transmog?),
                a => Figure::Head(Outfit { gender: a.gender, worn: a.worn, colours: a.colours }),
            },
        };
        self.assets.figure(config, figure, frames.0, frames.1)
    }

    pub fn draw(&mut self, canvas: &mut Canvas, model: &Model, view: ObjectView, middle: (i32, i32)) {
        self.renderer.draw_object_at(canvas, &self.palette, model, view, middle);
    }
}

/// Colours empty pixels that touch one of a kind. Goes column by column from the bottom right, and
/// sees its own results, as the original does.
fn trace(pixels: &mut [u32], touches: impl Fn(u32) -> bool, colour: u32) {
    for x in (0..SIZE).rev() {
        for y in (0..SIZE).rev() {
            let at = x + y * SIZE;
            if pixels[at] == 0
                && (x > 0 && touches(pixels[at - 1])
                    || y > 0 && touches(pixels[at - SIZE])
                    || x < SIZE - 1 && touches(pixels[at + 1])
                    || y < SIZE - 1 && touches(pixels[at + SIZE]))
            {
                pixels[at] = colour;
            }
        }
    }
}

fn shade(pixels: &mut [u32]) {
    for x in (1..SIZE).rev() {
        for y in (1..SIZE).rev() {
            let at = x + y * SIZE;
            if pixels[at] == 0 && pixels[at - SIZE - 1] > 0 {
                pixels[at] = SHADOW;
            }
        }
    }
}
