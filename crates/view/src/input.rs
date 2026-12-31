//! Mouse and keyboard.

use crate::{
    View, camera, interface, local::{Aim, Area, Cross, Drag, Prompt, Purpose, Slot},
    menu::{self, Action, Choice, Menu},
    panels, special,
};
use lc_cache::interface::{Button as ButtonKind, Kind};
use lc_client::{Design, Hands, MapClick, Session, Verb};
use lc_render::{cos, sin};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

/// Keys other than characters. They only matter while they are held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Control,
}

/// Cycles that an item shows it was clicked, and how much of that is left after a drag.
const PRESSED: i32 = 15;
const RELEASED: i32 = 5;
const MAX_TYPED: usize = 80;

const ADD_FRIEND: u16 = 201;
const REMOVE_FRIEND: u16 = 202;
const LOGOUT: u16 = 205;
const BANK: u16 = 206;
const ACCEPT_DESIGN: u16 = 326;
const ADD_IGNORE: u16 = 501;
const REMOVE_IGNORE: u16 = 502;

/// Client settings that change what the mouse does.
const ONE_BUTTON: i32 = 5;
const BANK_INSERTS: i32 = 9;

const COLOURS: [&str; 12] = ["yellow:", "red:", "green:", "cyan:", "purple:", "white:", "flash1:", "flash2:", "flash3:", "glow1:", "glow2:", "glow3:"];
const EFFECTS: [&str; 5] = ["wave:", "wave2:", "shake:", "scroll:", "slide:"];

/// Left, right, top and bottom of the side tabs, all inclusive.
const TABS: [(i32, i32, i32, i32); 14] = [
    (539, 573, 169, 204),
    (569, 599, 168, 204),
    (597, 627, 168, 204),
    (625, 669, 168, 202),
    (666, 696, 168, 204),
    (694, 724, 168, 204),
    (722, 756, 169, 204),
    (540, 574, 466, 501),
    (572, 602, 466, 502),
    (599, 629, 466, 502),
    (627, 671, 467, 501),
    (669, 699, 466, 502),
    (696, 726, 466, 502),
    (724, 758, 466, 501),
];

/// Removes a style such as `wave:` from the start of a message and returns its number.
fn style(text: &mut String, styles: &[&str]) -> Option<u8> {
    let found = styles.iter().position(|s| text.get(..s.len()).is_some_and(|start| start.eq_ignore_ascii_case(s)))?;
    text.drain(..styles[found].len());
    Some(found as u8)
}

fn is_text(c: char) -> bool {
    (' '..='z').contains(&c)
}

fn edit(text: &mut String, c: char, allowed: bool, limit: usize) {
    if c == '\u{8}' {
        text.pop();
    } else if allowed && text.len() < limit {
        text.push(c);
    }
}

impl View {
    /// The mouse moved to a point of the screen.
    pub fn mouse_move(&mut self, x: i32, y: i32) {
        self.touched = true;
        self.local.mouse = (x, y);
        if let Some(drag) = &mut self.local.drag {
            drag.moved |= (x - drag.grab.0).abs() > 5 || (y - drag.grab.1).abs() > 5;
        }
    }

    /// Tells the server what the mouse, the camera and the focus do. Call this every cycle for somebody who plays by hand.
    pub fn watch(&self, session: &mut Session, focused: bool) {
        session.watch(self.hands(None, focused));
    }

    fn hands(&self, click: Option<bool>, focused: bool) -> Hands {
        let camera = &self.stage.camera;
        Hands { mouse: self.local.mouse, click, turning: (camera.steer != Default::default()).then_some((camera.pitch, camera.yaw)), focused }
    }

    /// A mouse button went down. The choices are those that the last frame showed.
    pub fn mouse_down(&mut self, session: &mut Session, button: Button) {
        self.touched = true;
        self.held = button == Button::Left;
        session.watch(self.hands(Some(button == Button::Right), true));
        let at = self.local.mouse;
        if button == Button::Left && session.game().ui.tutorial_message.is_some() {
            session.dismiss_tutorial_message();
            return;
        }
        // Choosing a tab does not end casting a spell.
        let on_tabs = self.local.aim.is_spell() && at.0 >= 516 && (160..=205).contains(&at.1);
        if self.local.drag.is_none() && !(button == Button::Left && on_tabs) {
            self.click(session, button, at);
        }
        if button == Button::Left {
            self.map_click(session, at);
            if let Some(tab) = TABS.iter().position(|&(l, r, t, b)| (l..=r).contains(&at.0) && (t..=b).contains(&at.1))
                && session.game().ui.tabs[tab].is_some()
            {
                session.select_tab(tab as u8);
            }
            self.mode_click(session, at);
        }
    }

    fn click(&mut self, session: &mut Session, mut button: Button, at: (i32, i32)) {
        if let Some(menu) = &self.local.menu {
            if button == Button::Left {
                let chosen = menu.choice_at(at).map(|i| menu.choices[i].clone());
                self.local.menu = None;
                if let Some(choice) = chosen {
                    self.act(session, choice, None);
                }
            }
            return;
        }
        let Some(best) = self.choices.last().cloned() else { return };
        if button == Button::Left {
            let slot = match best.action {
                Action::InvButton(slot, _) | Action::Held(slot, Verb::Op(_)) | Action::UseItem { slot, .. } => Some(slot),
                // Something with only an examine option can still be moved.
                Action::Examine(_) => self.hovered.filter(|_| best.low),
                _ => None,
            };
            if let Some(slot) = slot.filter(|s| moves(session, *s).is_some()) {
                self.local.drag = Some(Drag { from: slot, area: self.area_of(session, slot), grab: at, cycles: 0, moved: false });
                return;
            }
            if self.prefers_menu(session) {
                button = Button::Right;
            }
        }
        match button {
            Button::Left => self.act(session, best, Some(at)),
            Button::Right => self.local.menu = Menu::open(&self.art, self.choices.clone(), at),
        }
    }

    fn prefers_menu(&self, session: &Session) -> bool {
        let single = panels::setting(session.game(), session.assets(), ONE_BUTTON) == 1;
        self.choices.len() > 2 && (single || matches!(self.choices.last(), Some(Choice { action: Action::AddFriend(_), .. })))
    }

    fn area_of(&self, session: &Session, slot: Slot) -> Area {
        let root = session.assets().interfaces.get(slot.component).map(|c| c.layer);
        let ui = &session.game().ui;
        if root.is_none() {
            Area::Side
        } else if root == ui.main {
            Area::Game
        } else if root == ui.chat {
            Area::Chat
        } else {
            Area::Side
        }
    }

    /// The mouse button went up.
    pub fn mouse_up(&mut self, session: &mut Session) {
        self.touched = true;
        self.held = false;
        let Some(drag) = self.local.drag.take() else { return };
        if drag.moved && drag.cycles >= 5 {
            let over = menu::find(session, &self.art, &self.local, &[], self.chat_scroll).slot;
            if let Some(to) = over.filter(|to| to.component == drag.from.component && to.slot != drag.from.slot) {
                let ui = &session.game().ui;
                let empty = ui.inventory(to.component).get(to.slot as usize).copied().flatten().is_none();
                let bank = session.assets().interfaces.get(to.component).is_some_and(|c| c.clientcode == BANK);
                let insert = bank && !empty && panels::setting(session.game(), session.assets(), BANK_INSERTS) == 1;
                let replace = moves(session, to) == Some(true);
                session.inv_move(to.component, drag.from.slot, to.slot, insert, replace);
            }
        } else if self.prefers_menu(session) {
            self.local.menu = Menu::open(&self.art, self.choices.clone(), drag.grab);
        } else if let Some(best) = self.choices.last().cloned() {
            self.act(session, best, Some(drag.grab));
        }
        if let Some(pressed) = &mut self.local.pressed {
            pressed.1 = RELEASED;
        }
    }

    fn map_click(&mut self, session: &mut Session, (x, y): (i32, i32)) {
        let (x, y) = (x - 575, y - 9);
        let game = session.game();
        if game.minimap_state != 0 || !(0..146).contains(&x) || !(0..151).contains(&y) {
            return;
        }
        let (x, y, yaw) = (x - 73, y - 75, self.stage.camera.yaw);
        let (angle, zoom) = self.stage.camera.drift.unwrap_or_default().map();
        let turned = (yaw + angle) & 0x7ff;
        let (sin, cos) = ((sin(turned) * (zoom + 256)) >> 8, (cos(turned) * (zoom + 256)) >> 8);
        let (dx, dy) = ((y * sin + x * cos) >> 11, (y * cos - x * sin) >> 11);
        let (px, pz) = game.me.entity.motion().fine;
        session.walk_by_map((px + dx) >> 7, (pz - dy) >> 7, self.control, &MapClick { at: (x, y), yaw, angle, zoom });
    }

    fn mode_click(&mut self, session: &mut Session, (x, y): (i32, i32)) {
        if !(467..=499).contains(&y) {
            return;
        }
        let mut modes = session.game().chat_modes;
        match x {
            6..=106 => modes[0] = (modes[0] + 1) % 4,
            135..=235 => modes[1] = (modes[1] + 1) % 3,
            273..=373 => modes[2] = (modes[2] + 1) % 3,
            412..=512 => return self.report(session, String::new()),
            _ => return,
        }
        session.set_chat_modes(modes);
    }

    fn report(&mut self, session: &mut Session, name: String) {
        if session.open_report() {
            (self.local.report_name, self.local.report_mute) = (name, false);
        } else {
            session.notice("Please close the interface you have open before using 'report abuse'");
        }
    }

    /// Does what a choice says. `clicked` is where, unless it came from a menu.
    fn act(&mut self, session: &mut Session, choice: Choice, clicked: Option<(i32, i32)>) {
        session.cancel_count();
        let now = session.cycle();
        let mut used = false;
        let mut pressed = None;
        match choice.action {
            Action::Cancel => {}
            Action::Walk(at) => {
                let (x, y) = clicked.unwrap_or(at);
                self.walk = Some((x - 4, y - 4));
            }
            Action::Loc { x, z, id, verb } => {
                session.use_loc(x, z, id, verb);
                used = true;
            }
            Action::Npc(index, verb) => {
                session.use_npc(index, verb);
                used = true;
            }
            Action::Player(index, verb) => {
                session.use_player(index, verb);
                used = true;
            }
            Action::GroundItem { x, z, id, verb } => {
                session.use_ground_item(x, z, id, verb);
                used = true;
            }
            Action::Held(slot, verb) => {
                session.use_held(slot.component, slot.slot, verb);
                pressed = Some(slot);
            }
            Action::InvButton(slot, option) => {
                session.inv_button(slot.component, slot.slot, option);
                pressed = Some(slot);
            }
            Action::Click(component) => self.press(session, component),
            Action::CastSpell(component) => {
                let assets = session.assets().clone();
                if let Some(c) = assets.interfaces.get(component) {
                    self.local.aim = Aim::Spell { component, mask: c.target_mask, prompt: menu::spell_prompt(&c.target_verb, &c.target_base) };
                    if c.target_mask == menu::ON_HELD {
                        session.select_tab(3);
                    }
                }
                return;
            }
            Action::UseItem { slot, id } => {
                let name = session.assets().config.objs.get(id as usize).and_then(|o| o.name.as_deref()).unwrap_or("null").to_owned();
                self.local.aim = Aim::Item { slot, id, name };
                return;
            }
            Action::Examine(text) => session.notice(&text),
            Action::AcceptTrade(name) => accept(session, &name, 4),
            Action::AcceptDuel(name) => accept(session, &name, 1),
            Action::Report(name) => self.report(session, name),
            Action::AddFriend(name) => drop(session.add_friend(&name)),
            Action::AddIgnore(name) => drop(session.add_ignore(&name)),
            Action::RemoveFriend(name) => drop(session.remove_friend(&name)),
            Action::RemoveIgnore(name) => drop(session.remove_ignore(&name)),
            Action::Message(name) => {
                if session.game().friends.iter().any(|f| f.name == name && f.world > 0) {
                    let question = format!("Enter message to send to {name}");
                    self.ask(session, Purpose::Message(name), question);
                }
            }
        }
        if used {
            let at = self.local.mouse;
            self.local.cross = Some(Cross { at: clicked.unwrap_or(at), used: true, start: now });
        }
        if let Some(slot) = pressed {
            self.local.pressed = Some((slot, PRESSED));
        }
        self.local.aim = Aim::None;
    }

    fn ask(&mut self, session: &mut Session, purpose: Purpose, question: impl Into<String>) {
        session.cancel_count();
        self.local.prompt = Some(Prompt { purpose, question: question.into(), typed: String::new() });
    }

    /// Presses a button of an interface. Some mean something to the client itself.
    fn press(&mut self, session: &mut Session, component: u16) {
        let assets = session.assets().clone();
        let Some(c) = assets.interfaces.get(component) else { return };
        if c.button != ButtonKind::Ok || c.clientcode == 0 {
            session.click(component);
            return;
        }
        let friends = session.game().friend_status == 2;
        match c.clientcode {
            ADD_FRIEND if friends => self.ask(session, Purpose::AddFriend, "Enter name of friend to add to list"),
            REMOVE_FRIEND if friends => self.ask(session, Purpose::RemoveFriend, "Enter name of friend to delete from list"),
            ADD_IGNORE => self.ask(session, Purpose::AddIgnore, "Enter name of player to add to list"),
            REMOVE_IGNORE => self.ask(session, Purpose::RemoveIgnore, "Enter name of player to delete from list"),
            LOGOUT => drop(session.click(component)),
            ACCEPT_DESIGN => {
                if let Some(design) = &self.local.design {
                    session.save_design(design);
                }
                session.click(component);
            }
            special::MOD_MUTE => self.local.report_mute = !self.local.report_mute,
            code if special::REPORT_RULES.contains(&code) => {
                if self.local.report_name.is_empty() {
                    session.close_modal();
                } else {
                    session.report(&self.local.report_name, (code - special::REPORT_RULES.start()) as u8, self.local.report_mute);
                }
            }
            special::SWITCH_TO_MALE => self.switch(session, false),
            special::SWITCH_TO_FEMALE => self.switch(session, true),
            code @ 300..=313 => {
                if let Some(design) = &mut self.local.design {
                    change_part(session, design, (code as usize - 300) / 2, code & 1 == 1);
                }
            }
            code @ 314..=323 => {
                if let Some(design) = &mut self.local.design {
                    let part = (code as usize - 314) / 2;
                    let count = lc_client::DESIGN_COLOURS[part];
                    design.colours[part] = (design.colours[part] + if code & 1 == 1 { 1 } else { count - 1 }) % count;
                }
            }
            _ => {}
        }
    }

    fn switch(&mut self, session: &Session, female: bool) {
        if let Some(design) = self.local.design.as_mut().filter(|d| d.female != female) {
            *design = Design { colours: design.colours, ..session.default_design(female) };
        }
    }

    /// A key that types a character. Enter is `'\n'` and backspace `'\u{8}'`.
    pub fn type_char(&mut self, session: &mut Session, c: char) {
        self.touched = true;
        let enter = c == '\n';
        let ui = &session.game().ui;
        let reporting = ui.main.is_some() && ui.main == session.assets().interfaces.layer_with_code(special::REPORT_INPUT);
        if reporting {
            edit(&mut self.local.report_name, c, c.is_ascii_alphanumeric() || c == ' ', 12);
        } else if let Some(prompt) = &mut self.local.prompt {
            edit(&mut prompt.typed, c, is_text(c), MAX_TYPED);
            if enter && let Some(prompt) = self.local.prompt.take() {
                answer(session, prompt);
            }
        } else if ui.count_dialog {
            edit(&mut self.local.count, c, c.is_ascii_digit(), 10);
            if enter {
                let count = std::mem::take(&mut self.local.count);
                if count.is_empty() {
                    session.cancel_count();
                } else {
                    session.enter_count(count.parse().unwrap_or(0));
                }
            }
        } else if ui.chat.is_none() {
            let allowed = is_text(c) || self.local.typed.starts_with("::") && c.is_ascii_graphic();
            edit(&mut self.local.typed, c, allowed, MAX_TYPED);
            if enter && !self.local.typed.is_empty() {
                let mut text = std::mem::take(&mut self.local.typed);
                if let Some(command) = text.strip_prefix("::") {
                    if !self.debug.command(session, command) {
                        session.command(command);
                    }
                } else {
                    let colour = style(&mut text, &COLOURS).unwrap_or(0);
                    let effect = style(&mut text, &EFFECTS).map_or(0, |e| e + 1);
                    session.say_styled(&text, colour, effect);
                }
            }
        }
    }

    /// A key went down or up.
    pub fn key(&mut self, key: Key, down: bool) {
        let steer = &mut self.stage.camera.steer;
        let camera::Steer { yaw, pitch } = *steer;
        let set = |now: i32, way: i32| if down { way } else if now == way { 0 } else { now };
        match key {
            Key::Left => steer.yaw = set(yaw, -1),
            Key::Right => steer.yaw = set(yaw, 1),
            Key::Up => steer.pitch = set(pitch, 1),
            Key::Down => steer.pitch = set(pitch, -1),
            Key::Control => self.control = down,
        }
    }

    /// Moves scrollbars under the mouse.
    pub(crate) fn scroll(&mut self, session: &mut Session, bars: &[menu::Bar], elapsed: i32) {
        let cycles = if self.held { elapsed } else { 0 };
        let (held, mut holds) = (std::mem::take(&mut self.grip), false);
        for bar in bars {
            let position = bar.pull(self.local.mouse, cycles, held, &mut holds);
            if position != bar.position {
                session.scroll(bar.layer, position);
            }
        }
        let (x, y) = self.local.mouse;
        if session.game().ui.chat.is_none() && x > 448 && x < 560 && y > 332 {
            let bottom = self.chat_height - panels::CHAT_HEIGHT;
            let bar = menu::Bar { layer: 0, at: (17 + 463, 357), content: self.chat_height, height: panels::CHAT_HEIGHT, position: bottom - self.chat_scroll };
            self.chat_scroll = bottom - bar.pull((x, y), cycles, held, &mut holds);
        }
        self.grip = holds;
    }
}

/// Whether items can be moved between the slots of this inventory, and if so, whether one that is
/// moved replaces what is there instead of changing places with it.
fn moves(session: &Session, slot: Slot) -> Option<bool> {
    match interface::Part::new(session.assets(), session.game(), slot.component)?.component.kind {
        Kind::Inv { swap, replace, .. } => (swap || replace).then_some(replace),
        _ => None,
    }
}

fn accept(session: &mut Session, name: &str, option: u8) {
    let player = session.game().players.iter().find(|p| p.name().eq_ignore_ascii_case(name)).map(|p| p.index);
    match player {
        Some(index) => drop(session.use_player(index, Verb::Op(option))),
        None => session.notice(&format!("Unable to find {name}")),
    }
}

fn answer(session: &mut Session, prompt: Prompt) {
    let Prompt { purpose, typed, .. } = prompt;
    match purpose {
        Purpose::AddFriend => drop(session.add_friend(&typed)),
        Purpose::RemoveFriend => drop(session.remove_friend(&typed)),
        Purpose::AddIgnore => drop(session.add_ignore(&typed)),
        Purpose::RemoveIgnore => drop(session.remove_ignore(&typed)),
        Purpose::Message(name) if !typed.is_empty() => session.message_friend(&name, &typed),
        Purpose::Message(_) => {}
    }
}

/// Changes to the next or previous body part of a kind that people can choose.
fn change_part(session: &Session, design: &mut Design, part: usize, forward: bool) {
    let idks = &session.assets().config.idks;
    let (count, wanted) = (idks.len(), (part + if design.female { 7 } else { 0 }) as i32);
    if design.parts[part] == 255 || count == 0 {
        return;
    }
    let step = if forward { 1 } else { count - 1 };
    let mut id = design.parts[part] as usize;
    for _ in 0..count {
        id = (id + step) % count;
        if !idks[id].disable && idks[id].part == wanted {
            design.parts[part] = id as u8;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{COLOURS, EFFECTS, style};

    #[test]
    fn styles() {
        let mut text = "GLOW1:wave2:hello".to_owned();
        assert_eq!(style(&mut text, &COLOURS), Some(9));
        assert_eq!(style(&mut text, &EFFECTS), Some(1));
        assert_eq!((style(&mut text, &COLOURS), &*text), (None, "hello"));
    }
}
