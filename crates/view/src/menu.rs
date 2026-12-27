//! What the player can do with whatever is under the mouse.

use crate::{
    Local,
    art::Art,
    interface::{Part, SLOT, slot_place},
    local::{Aim, Area, Slot},
    panels,
    special::{self, Entry},
};
use lc_cache::{
    Assets,
    config::{LocType, NpcType, ObjType},
    interface::{Button, Kind},
};
use lc_client::{Game, MessageKind, Player, Session, Verb};
use lc_io::text;
use lc_render::Canvas;

const GAME: (i32, i32, i32, i32) = (4, 4, 512, 334);
const SIDE: (i32, i32, i32, i32) = (553, 205, 190, 261);
const CHAT: (i32, i32, i32, i32) = (17, 357, 479, 96);
const LINE: i32 = 15;
/// Crowds don't fill the menu beyond this.
const MANY: usize = 400;

/// What a spell can be cast on, as bits of its mask.
const ON_OBJ: u16 = 1;
const ON_NPC: u16 = 2;
const ON_LOC: u16 = 4;
const ON_PLAYER: u16 = 8;
pub(crate) const ON_HELD: u16 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Cancel,
    /// To what is at this point of the screen.
    Walk((i32, i32)),
    Loc { x: i32, z: i32, id: u16, verb: Verb },
    Npc(u16, Verb),
    Player(u16, Verb),
    GroundItem { x: i32, z: i32, id: u16, verb: Verb },
    Held(Slot, Verb),
    InvButton(Slot, u8),
    /// Any other button.
    Click(u16),
    CastSpell(u16),
    UseItem { slot: Slot, id: u16 },
    /// Says something about it.
    Examine(String),
    AcceptTrade(String),
    AcceptDuel(String),
    Report(String),
    AddFriend(String),
    AddIgnore(String),
    RemoveFriend(String),
    RemoveIgnore(String),
    Message(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub text: String,
    pub action: Action,
    /// Never what a plain click does if there is anything else.
    pub low: bool,
}

/// An open menu, with its place in an area. The best choice comes last, and shows at the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Menu {
    pub area: Area,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub choices: Vec<Choice>,
}

/// What is under the mouse.
#[derive(Debug, Default)]
pub(crate) struct Hover {
    pub choices: Vec<Choice>,
    /// Per [`Area`], the component that changes its looks.
    pub over: [Option<u16>; 3],
    pub slot: Option<Slot>,
    /// Layers whose scrollbars are under the mouse, with place, contents and height.
    pub bars: Vec<Bar>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Bar {
    pub layer: u16,
    pub at: (i32, i32),
    pub content: i32,
    pub height: i32,
    pub position: i32,
}

impl Bar {
    /// Where the mouse moves it, `cycles` after the last time. `held` is whether the grip was held
    /// before, and says afterwards whether it is.
    pub fn pull(&self, (x, y): (i32, i32), cycles: i32, held: bool, holds: &mut bool) -> i32 {
        let (x, y) = (x - self.at.0, y - self.at.1);
        let reach = if held { 32 } else { 0 };
        let position = if (0..16).contains(&x) && (0..16).contains(&y) {
            self.position - cycles * 4
        } else if (0..16).contains(&x) && (self.height - 16..self.height).contains(&y) {
            self.position + cycles * 4
        } else if (-reach..reach + 16).contains(&x) && (16..self.height - 16).contains(&y) && cycles > 0 {
            *holds = true;
            let grip = ((self.height - 32) * self.height / self.content.max(1)).max(8);
            (self.content - self.height) * (y - grip / 2 - 16) / (self.height - grip - 32).max(1)
        } else {
            self.position
        };
        position.clamp(0, (self.content - self.height).max(0))
    }
}

pub(crate) fn area_at((x, y): (i32, i32)) -> Option<Area> {
    let inside = |(l, t, w, h): (i32, i32, i32, i32)| x > l && y > t && x < l + w && y < t + h;
    [(GAME, Area::Game), (SIDE, Area::Side), (CHAT, Area::Chat)].into_iter().find(|a| inside(a.0)).map(|a| a.1)
}

fn bounds(area: Area) -> (i32, i32, i32, i32) {
    match area {
        Area::Game => GAME,
        Area::Side => SIDE,
        Area::Chat => CHAT,
    }
}

impl Menu {
    /// Opens where the mouse was clicked, within that area. `None` between the areas.
    pub fn open(art: &Art, choices: Vec<Choice>, at: (i32, i32)) -> Option<Self> {
        let area = area_at(at)?;
        let (left, top, w, h) = bounds(area);
        let font = &art.fonts[2];
        let widest = choices.iter().map(|c| font.tagged_width(&c.text)).max().unwrap_or(0);
        let width = widest.max(font.tagged_width("Choose Option")) + 8;
        let height = choices.len() as i32 * LINE + 21;
        let x = at.0 - width / 2 - left;
        // The original checks the left edge last in the game area, and first elsewhere.
        let x = if area == Area::Game { x.min(w - width).max(0) } else if x < 0 { 0 } else { x.min(w - width) };
        let y = at.1 - top;
        let y = if area == Area::Game { y.min(h - height).max(0) } else { y.min(h - height) };
        Some(Menu { area, x, y, width, height: height + 1, choices })
    }

    fn local(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let (left, top, ..) = bounds(self.area);
        (x - left, y - top)
    }

    /// The choice at a point of the screen.
    pub fn choice_at(&self, mouse: (i32, i32)) -> Option<usize> {
        let (x, y) = self.local(mouse);
        (0..self.choices.len()).rev().find(|&i| {
            let line = self.line(i);
            x > self.x && x < self.x + self.width && y > line - 13 && y < line + 3
        })
    }

    fn line(&self, i: usize) -> i32 {
        self.y + (self.choices.len() - 1 - i) as i32 * LINE + 31
    }

    /// Whether the mouse is so far away that the menu closes.
    pub fn is_left(&self, mouse: (i32, i32)) -> bool {
        let (x, y) = self.local(mouse);
        x < self.x - 10 || x > self.x + self.width + 10 || y < self.y - 10 || y > self.y + self.height + 10
    }

    pub fn draw(&self, canvas: &mut Canvas, art: &Art, mouse: (i32, i32)) {
        const BACK: u32 = 0x5d5447;
        let Menu { x, y, width: w, height: h, .. } = *self;
        let font = &art.fonts[2];
        canvas.fill_rect(x, y, w, h, BACK);
        canvas.fill_rect(x + 1, y + 1, w - 2, 16, 0);
        canvas.draw_rect(x + 1, y + 18, w - 2, h - 19, 0);
        font.draw(canvas, "Choose Option", x + 3, y + 14, BACK);
        let chosen = self.choice_at(mouse);
        for (i, choice) in self.choices.iter().enumerate() {
            let rgb = if chosen == Some(i) { 0xffff00 } else { 0xffffff };
            font.draw_tagged(canvas, &choice.text, x + 3, self.line(i), rgb, true);
        }
    }
}

/// Writes what a click would do at the top of the game area.
pub(crate) fn feedback(canvas: &mut Canvas, art: &Art, choices: &[Choice], aim: &Aim, cycle: i64) {
    let mut text = match (choices, aim) {
        ([] | [_], Aim::None) => return,
        ([] | [_], Aim::Item { name, .. }) => format!("Use {name} with..."),
        ([] | [_], Aim::Spell { prompt, .. }) => format!("{prompt}..."),
        ([.., best], _) => best.text.clone(),
    };
    if choices.len() > 2 {
        text += &format!("@whi@ / {} more options", choices.len() - 2);
    }
    art.fonts[2].draw_jittered(canvas, &text, 4, 15, 0xffffff, true, cycle / 1000);
}

/// How dangerous someone is, as a colour from red to green.
fn danger(own: i32, other: i32) -> &'static str {
    match own - other {
        ..-9 => "@red@",
        -9..-6 => "@or3@",
        -6..-3 => "@or2@",
        -3..0 => "@or1@",
        0 => "@yel@",
        1..=3 => "@gr1@",
        4..=6 => "@gr2@",
        7..=9 => "@gr3@",
        10.. => "@gre@",
    }
}

fn describe(desc: &Option<Box<str>>, name: &Option<Box<str>>) -> String {
    desc.as_deref().map_or_else(|| format!("It's a {}.", name_of(name)), str::to_owned)
}

fn name_of(name: &Option<Box<str>>) -> &str {
    name.as_deref().unwrap_or("null")
}

/// The spell's name with its verb around it, as in "Cast Wind strike on".
pub(crate) fn spell_prompt(verb: &str, base: &str) -> String {
    let (first, rest) = verb.split_once(' ').unwrap_or((verb, verb));
    format!("{first} {base} {rest}")
}

struct Finder<'a> {
    game: &'a Game,
    assets: &'a Assets,
    art: &'a Art,
    local: &'a Local,
    mouse: (i32, i32),
    found: Hover,
}

/// Finds out what is under the mouse. `picked` is what the scene has there.
pub(crate) fn find(session: &Session, art: &Art, local: &Local, picked: &[i32], chat_scroll: i32) -> Hover {
    let mut f = Finder { game: session.game(), assets: session.assets(), art, local, mouse: local.mouse, found: Hover::default() };
    f.add("Cancel".into(), Action::Cancel, true);
    f.private_messages();
    let ui = &f.game.ui;
    match area_at(f.mouse) {
        Some(Area::Game) => match ui.main {
            Some(root) => f.root(root, Area::Game),
            None => f.world(picked),
        },
        Some(Area::Side) => {
            if let Some(root) = ui.side.or(ui.tabs.get(ui.active_tab as usize).copied().flatten()) {
                f.root(root, Area::Side);
            }
        }
        Some(Area::Chat) => match ui.chat {
            Some(root) => f.root(root, Area::Chat),
            None if f.mouse.1 < 434 && f.mouse.0 < 426 => f.chat(chat_scroll),
            None => {}
        },
        None => {}
    }
    f.found.choices.sort_by_key(|c| !c.low);
    f.found
}

impl Finder<'_> {
    fn add(&mut self, text: String, action: Action, low: bool) {
        self.found.choices.push(Choice { text, action, low });
    }

    /// Offers an armed item or spell, if there is one. Returns false if ordinary options apply.
    fn aimed(&mut self, on: u16, target: &str, action: impl FnOnce(Verb) -> Action) -> bool {
        match &self.local.aim {
            Aim::None => return false,
            Aim::Item { slot, id, name } => {
                let verb = Verb::Item { id: *id, slot: slot.slot, component: slot.component };
                self.add(format!("Use {name} with {target}"), action(verb), false);
            }
            Aim::Spell { component, mask, prompt } => {
                if mask & on != 0 {
                    self.add(format!("{prompt} {target}"), action(Verb::Spell(*component)), false);
                }
            }
        }
        true
    }

    /// Options about someone who wrote something.
    fn about(&mut self, name: &str, low: bool) {
        if self.game.staff_level >= 1 {
            self.add(format!("Report abuse @whi@{name}"), Action::Report(name.into()), low);
        }
        self.add(format!("Add ignore @whi@{name}"), Action::AddIgnore(name.into()), low);
        self.add(format!("Add friend @whi@{name}"), Action::AddFriend(name.into()), low);
    }

    fn private_messages(&mut self) {
        if !panels::splits_private(self.game, self.assets) {
            return;
        }
        let game = self.game;
        let (x, y) = (self.mouse.0, self.mouse.1 - 4);
        let first = game.reboot_at.is_some() as i32;
        let messages = game.messages.iter().rev().take(100).filter(|m| panels::passes(game, m, true, true));
        for (line, m) in (first..5).zip(messages) {
            let bottom = 329 - line * 13;
            if matches!(m.kind, MessageKind::PrivateFrom | MessageKind::StaffPrivateFrom(_)) && x > 4 && y > bottom - 10 && y <= bottom + 3 {
                let width = self.art.fonts[1].tagged_width(&format!("From:  {}{}", m.sender, m.text)) + 25;
                if x < width.min(450) + 4 {
                    self.about(&m.sender, true);
                }
            }
        }
    }

    fn chat(&mut self, scroll: i32) {
        let game = self.game;
        let y = self.mouse.1 - CHAT.1;
        let split = panels::splits_private(game, self.assets);
        for (line, m) in game.messages.iter().rev().take(100).filter(|m| panels::passes(game, m, split, false)).enumerate() {
            let bottom = scroll + 74 - line as i32 * 14;
            if bottom < -20 {
                break;
            }
            if y <= bottom - 14 || y > bottom {
                continue;
            }
            match m.kind {
                MessageKind::Public | MessageKind::StaffPublic(_) if m.sender == game.me.name() => {}
                MessageKind::Public | MessageKind::StaffPublic(_) | MessageKind::PrivateFrom | MessageKind::StaffPrivateFrom(_) => self.about(&m.sender, false),
                MessageKind::TradeRequest => self.add(format!("Accept trade @whi@{}", m.sender), Action::AcceptTrade(m.sender.clone()), false),
                MessageKind::DuelRequest => self.add(format!("Accept challenge @whi@{}", m.sender), Action::AcceptDuel(m.sender.clone()), false),
                MessageKind::Game | MessageKind::PrivateTo | MessageKind::FriendStatus => {}
            }
        }
    }

    fn world(&mut self, picked: &[i32]) {
        if self.local.aim == Aim::None {
            self.add("Walk here".into(), Action::Walk(self.mouse), false);
        }
        let game = self.game;
        let mut last = -1;
        for &code in picked {
            if code == last {
                continue;
            }
            last = code;
            let (x, z) = (game.base.0 + (code & 0x7f), game.base.1 + (code >> 7 & 0x7f));
            let id = (code >> 14 & 0x7fff) as u16;
            match code >> 29 & 3 {
                0 => {
                    let Some(player) = game.players.iter().find(|p| p.index == id) else { continue };
                    if centred(player.entity.motion().fine) {
                        self.crowd(player.entity.motion().fine, None, Some(id));
                    }
                    self.player(player);
                }
                1 => {
                    let Some(npc) = game.npc(id) else { continue };
                    if npc.entity.size == 1 && centred(npc.entity.motion().fine) {
                        self.crowd(npc.entity.motion().fine, Some(id), None);
                    }
                    self.npc(npc.kind, id);
                }
                2 => {
                    if game.find_loc(x, z, id).is_some()
                        && let Some(kind) = game.resolve_loc(id, &self.assets.config)
                    {
                        self.loc(kind, x, z, id);
                    }
                }
                _ => {
                    let here = |i: &&lc_client::GroundItem| (i.level, i.x, i.z) == (game.level, x, z);
                    for item in game.ground_items.iter().rev().filter(here) {
                        if let Some(kind) = self.assets.config.objs.get(item.id as usize) {
                            self.ground_item(kind, x, z, item.id);
                        }
                    }
                }
            }
        }
    }

    /// Everyone else who stands at the same place, as only one of them is drawn.
    fn crowd(&mut self, at: (i32, i32), npc: Option<u16>, player: Option<u16>) {
        for n in self.game.npcs.iter().filter(|n| n.entity.size == 1 && n.entity.motion().fine == at && Some(n.index) != npc) {
            self.npc(n.kind, n.index);
        }
        for p in self.game.players.iter().filter(|p| p.entity.motion().fine == at && Some(p.index) != player) {
            self.player(p);
        }
    }

    fn loc(&mut self, kind: &LocType, x: i32, z: i32, id: u16) {
        let name = format!("@cya@{}", name_of(&kind.name));
        if self.aimed(ON_LOC, &name, |verb| Action::Loc { x, z, id, verb }) {
            return;
        }
        for i in (0..5).rev() {
            if let Some(op) = &kind.op[i] {
                // The number of the fifth option puts it last in the original.
                self.add(format!("{op} {name}"), Action::Loc { x, z, id, verb: Verb::Op(i as u8 + 1) }, i == 4);
            }
        }
        self.add(format!("Examine {name}"), Action::Examine(describe(&kind.desc, &kind.name)), true);
    }

    fn own_level(&self) -> i32 {
        self.game.me.appearance.as_ref().map_or(0, |a| a.combat_level as i32)
    }

    fn npc(&mut self, kind: u16, index: u16) {
        let Some(kind): Option<&NpcType> = self.assets.config.npcs.get(kind as usize).filter(|_| self.found.choices.len() < MANY) else { return };
        let own = self.own_level();
        let mut name = format!("@yel@{}", name_of(&kind.name));
        if kind.vislevel != 0 {
            name += &format!("{} (level-{})", danger(own, kind.vislevel), kind.vislevel);
        }
        if self.aimed(ON_NPC, &name, |verb| Action::Npc(index, verb)) {
            return;
        }
        let attack = |op: &str| op.eq_ignore_ascii_case("attack");
        for attacks in [false, true] {
            for i in (0..5).rev() {
                if let Some(op) = kind.op[i].as_deref().filter(|op| attack(op) == attacks) {
                    self.add(format!("{op} {name}"), Action::Npc(index, Verb::Op(i as u8 + 1)), attacks && kind.vislevel > own);
                }
            }
        }
        self.add(format!("Examine {name}"), Action::Examine(describe(&kind.desc, &kind.name)), true);
    }

    fn player(&mut self, player: &Player) {
        let Some(a) = player.appearance.as_ref().filter(|_| self.found.choices.len() < MANY) else { return };
        let (own, level) = (self.own_level(), a.combat_level as i32);
        let name = match a.skill_level {
            0 => format!("@whi@{}{} (level-{level})", a.name, danger(own, level)),
            skill => format!("@whi@{} (skill-{skill})", a.name),
        };
        let index = player.index;
        if !self.aimed(ON_PLAYER, &name, |verb| Action::Player(index, verb)) {
            let own_team = self.game.me.appearance.as_ref().map_or(0, |a| a.team);
            let game = self.game;
            for (i, op) in game.player_ops.iter().enumerate().rev() {
                let Some((op, demoted)) = op else { continue };
                let low = if !op.eq_ignore_ascii_case("attack") {
                    *demoted
                } else if own_team != 0 && a.team != 0 {
                    own_team == a.team
                } else {
                    level > own
                };
                self.add(format!("{op} {name}"), Action::Player(index, Verb::Op(i as u8 + 1)), low);
            }
        }
        if let Some(walk) = self.found.choices.iter_mut().find(|c| matches!(c.action, Action::Walk(_))) {
            walk.text = format!("Walk here {name}");
        }
    }

    fn ground_item(&mut self, kind: &ObjType, x: i32, z: i32, id: u16) {
        let name = format!("@lre@{}", name_of(&kind.name));
        if self.aimed(ON_OBJ, &name, |verb| Action::GroundItem { x, z, id, verb }) {
            return;
        }
        for i in (0..5).rev() {
            let op = kind.op[i].as_deref().or((i == 2).then_some("Take"));
            if let Some(op) = op {
                self.add(format!("{op} {name}"), Action::GroundItem { x, z, id, verb: Verb::Op(i as u8 + 1) }, false);
            }
        }
        self.add(format!("Examine {name}"), Action::Examine(describe(&kind.desc, &kind.name)), true);
    }

    fn root(&mut self, id: u16, area: Area) {
        if let Some(part) = Part::new(self.assets, self.game, id) {
            let (x, y, ..) = bounds(area);
            self.layer(part, (x, y), 0, area);
        }
    }

    fn within(&self, (x, y): (i32, i32), w: i32, h: i32) -> bool {
        let (mx, my) = self.mouse;
        mx >= x && my >= y && mx < x + w && my < y + h
    }

    fn layer(&mut self, layer: Part, origin: (i32, i32), scroll: i32, area: Area) {
        let c = layer.component;
        // One pixel more than the layer has.
        if layer.hidden() || !self.within(origin, c.width + 1, c.height + 1) {
            return;
        }
        for child in c.children() {
            let Some(part) = Part::new(self.assets, self.game, child.id) else { continue };
            let c = part.component;
            let at = part.place(child, (origin.0, origin.1 - scroll));
            let inside = self.within(at, c.width, c.height);
            if inside {
                if c.over_layer >= 0 {
                    self.found.over[area as usize] = Some(c.over_layer as u16);
                } else if part.colours().is_some_and(|c| c.over != 0) {
                    self.found.over[area as usize] = Some(part.id);
                }
            }
            if let Kind::Layer { .. } = c.kind {
                let (content, position) = part.scroll(self.game);
                self.layer(part, at, position, area);
                if content > c.height {
                    self.found.bars.push(Bar { layer: part.id, at: (at.0 + c.width, at.1), content, height: c.height, position });
                }
                continue;
            }
            if inside {
                self.button(part);
            }
            if let Kind::Inv { .. } = c.kind {
                for slot in 0..c.slots() {
                    if self.within(slot_place(c, slot, at), SLOT, SLOT) {
                        self.slot(part, slot as u16);
                    }
                }
            }
        }
    }

    fn button(&mut self, part: Part) {
        let c = part.component;
        let plain = || (c.button_text.to_string(), Action::Click(part.id));
        let (text, action) = match c.button {
            Button::None => return,
            Button::Ok => {
                if let Some(entry) = special::entry(c.clientcode) {
                    return self.entry(entry);
                }
                plain()
            }
            Button::Target if self.local.aim.is_spell() => return,
            Button::Target => {
                let verb = c.target_verb.split(' ').next().unwrap_or("");
                (format!("{verb} @gre@{}", c.target_base), Action::CastSpell(part.id))
            }
            Button::Close => ("Close".into(), Action::Click(part.id)),
            Button::Continue if self.game.ui.resumed => return,
            Button::Toggle | Button::Select | Button::Continue => plain(),
        };
        self.add(text, action, false);
    }

    fn entry(&mut self, entry: Entry) {
        // Empty lines are no buttons.
        if !entry.exists(self.game) {
            return;
        }
        match entry {
            Entry::Friend(i) | Entry::FriendWorld(i) => {
                let name = self.game.friends[i].name.clone();
                self.add(format!("Remove @whi@{name}"), Action::RemoveFriend(name.clone()), false);
                self.add(format!("Message @whi@{name}"), Action::Message(name), false);
            }
            Entry::Ignore(i) => {
                let name = text::screen_name_of(self.game.ignores[i]);
                self.add(format!("Remove @whi@{name}"), Action::RemoveIgnore(name), false);
            }
        }
    }

    fn slot(&mut self, part: Part, index: u16) {
        let slot = Slot { component: part.id, slot: index };
        self.found.slot = Some(slot);
        let Kind::Inv { ops, usable, .. } = part.component.kind else { return };
        let Some(item) = self.game.ui.inventory(part.id).get(index as usize).copied().flatten() else { return };
        let Some(kind) = self.assets.config.objs.get(item.id as usize) else { return };
        let name = format!("@lre@{}", name_of(&kind.name));
        if ops {
            let itself = matches!(&self.local.aim, Aim::Item { slot: from, .. } if *from == slot);
            if itself || self.aimed(ON_HELD, &name, |verb| Action::Held(slot, verb)) {
                return;
            }
        }
        let held = |i: usize| Action::Held(slot, Verb::Op(i as u8 + 1));
        if ops {
            for i in [4, 3] {
                if let Some(op) = kind.iop[i].as_deref().or((i == 4).then_some("Drop")) {
                    self.add(format!("{op} {name}"), held(i), false);
                }
            }
        }
        if usable {
            self.add(format!("Use {name}"), Action::UseItem { slot, id: item.id }, false);
        }
        if ops {
            for i in (0..3).rev() {
                if let Some(op) = &kind.iop[i] {
                    self.add(format!("{op} {name}"), held(i), false);
                }
            }
        }
        for i in (0..5).rev() {
            if let Some(op) = &part.component.iop[i] {
                self.add(format!("{op} {name}"), Action::InvButton(slot, i as u8 + 1), false);
            }
        }
        let about = if item.count >= 100_000 { format!("{} x {}", item.count, name_of(&kind.name)) } else { describe(&kind.desc, &kind.name) };
        self.add(format!("Examine {name}"), Action::Examine(about), true);
    }
}

fn centred((x, z): (i32, i32)) -> bool {
    (x & 0x7f, z & 0x7f) == (64, 64)
}

#[cfg(test)]
mod tests {
    use super::{Bar, danger, spell_prompt};

    #[test]
    fn colours_of_danger() {
        assert_eq!([-10, -9, -7, -6, -4, -3, -1, 0, 1, 3, 4, 6, 7, 9, 10].map(|d| danger(50 + d, 50)), [
            "@red@", "@or3@", "@or3@", "@or2@", "@or2@", "@or1@", "@or1@", "@yel@", "@gr1@", "@gr1@", "@gr2@", "@gr2@", "@gr3@", "@gr3@", "@gre@"
        ]);
    }

    #[test]
    fn spells() {
        assert_eq!(spell_prompt("Cast on", "Wind strike"), "Cast Wind strike on");
    }

    #[test]
    fn scrollbars() {
        let bar = Bar { layer: 0, at: (100, 100), content: 500, height: 200, position: 50 };
        let pull = |mouse, cycles, held| {
            let mut holds = false;
            (bar.pull(mouse, cycles, held, &mut holds), holds)
        };
        assert_eq!(pull((105, 105), 2, false), (42, false));
        assert_eq!(pull((105, 295), 2, false), (58, false));
        assert_eq!(pull((105, 280), 1, false), (300, true));
        assert_eq!(pull((90, 200), 1, false), (50, false));
        assert_eq!(pull((90, 200), 1, true), (151, true));
        assert_eq!(pull((105, 200), 0, true), (50, false));
    }
}
