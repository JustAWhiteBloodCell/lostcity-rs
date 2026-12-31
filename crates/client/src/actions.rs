//! What a player can do. Each action writes the same packets as the original client.

use crate::{
    Event, Friend, Game, Goal, MessageKind, Session,
    entity::COLOURS,
    find_route,
    prot::client::*,
};
use lc_cache::interface::{Button, Kind};
use lc_io::text;

/// How to interact with something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    /// One of its options, from 1 to 5.
    Op(u8),
    /// The spell that a component stands for.
    Spell(u16),
    /// An item from an inventory slot.
    Item { id: u16, slot: u16, component: u16 },
}

/// Opcodes for options 1 to 5, spells and items.
struct Ops([u8; 5], u8, u8);

const OBJ: Ops = Ops([OPOBJ1, OPOBJ2, OPOBJ3, OPOBJ4, OPOBJ5], OPOBJT, OPOBJU);
const NPC: Ops = Ops([OPNPC1, OPNPC2, OPNPC3, OPNPC4, OPNPC5], OPNPCT, OPNPCU);
const LOC: Ops = Ops([OPLOC1, OPLOC2, OPLOC3, OPLOC4, OPLOC5], OPLOCT, OPLOCU);
const PLAYER: Ops = Ops([OPPLAYER1, OPPLAYER2, OPPLAYER3, OPPLAYER4, OPPLAYER5], OPPLAYERT, OPPLAYERU);
const HELD: Ops = Ops([OPHELD1, OPHELD2, OPHELD3, OPHELD4, OPHELD5], OPHELDT, OPHELDU);
const INV_BUTTON: [u8; 5] = [INV_BUTTON1, INV_BUTTON2, INV_BUTTON3, INV_BUTTON4, INV_BUTTON5];

const LOGOUT_CODE: u16 = 205;

/// A character's looks, as chosen at the start of the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design {
    pub female: bool,
    /// Body part configs for hair, beard, torso, arms, hands, legs and feet.
    pub parts: [u8; 7],
    /// Hair, torso, legs, feet and skin.
    pub colours: [u8; 5],
}

/// What the original says about a click on the map, besides where to go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MapClick {
    /// Pixels right of and below the middle of the map.
    pub at: (i32, i32),
    /// Where the camera looks, how far the map is turned from that, and how much larger it is in 256ths.
    pub yaw: i32,
    pub angle: i32,
    pub zoom: i32,
}

impl Session {
    /// The first available part of each kind, which is what the design screen starts with.
    pub fn default_design(&self, female: bool) -> Design {
        let first = |part: i32| self.assets.config.idks.iter().position(|k| !k.disable && k.part == part).map_or(255, |i| i as u8);
        Design { female, parts: std::array::from_fn(|i| first(i as i32 + if female { 7 } else { 0 })), colours: [0; 5] }
    }

    /// One that is made up, the same for the same number.
    pub fn random_design(&self, female: bool, mut seed: u32) -> Design {
        let mut roll = |count: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as usize % count.max(1)
        };
        let mut design = self.default_design(female);
        for (i, part) in design.parts.iter_mut().enumerate() {
            let kind = i as i32 + if female { 7 } else { 0 };
            let fits: Vec<_> = self.assets.config.idks.iter().enumerate().filter(|(_, k)| !k.disable && k.part == kind).map(|(n, _)| n as u8).collect();
            *part = fits.get(roll(fits.len())).copied().unwrap_or(*part);
        }
        design.colours = COLOURS.map(|count| roll(count as usize) as u8);
        design
    }

    pub fn save_design(&mut self, design: &Design) {
        self.out.op(IDK_SAVEDESIGN);
        self.out.p1(design.female as i32);
        self.out.data.extend(design.parts);
        self.out.data.extend(design.colours.iter().zip(COLOURS).map(|(&c, count)| c.min(count - 1)));
    }

    /// Walks to a world tile, or next to it if it is blocked. Returns whether there is a way.
    pub fn walk_to(&mut self, x: i32, z: i32, run: bool) -> bool {
        self.walk(MOVE_GAMECLICK, (x, z), Goal::Tile, true, run).is_some()
    }

    /// Like [`Session::walk_to`], for a click on the map, of which the original says more.
    pub fn walk_by_map(&mut self, x: i32, z: i32, run: bool, click: &MapClick) -> bool {
        let Some(end) = self.walk(MOVE_MINIMAPCLICK, (x, z), Goal::Tile, true, run) else { return false };
        let (px, pz) = self.game.me.entity.motion().fine;
        let (bx, bz) = self.game.base;
        let out = &mut self.out;
        out.p1(click.at.0);
        out.p1(click.at.1);
        out.p2(click.yaw);
        out.p1(57);
        out.p1(click.angle);
        out.p1(click.zoom);
        out.p1(89);
        out.p2(px - bx * 128);
        out.p2(pz - bz * 128);
        out.p1((end != (x, z)) as i32);
        out.p1(63);
        true
    }

    fn walk(&mut self, opcode: u8, (x, z): (i32, i32), goal: Goal, nearest: bool, run: bool) -> Option<(i32, i32)> {
        let g = &*self.game;
        g.scene.as_ref()?;
        let (bx, bz) = g.base;
        let (px, pz) = g.me.entity.tile();
        let map = &g.collision[g.level as usize & 3];
        let route = find_route(map, (px - bx, pz - bz), (x - bx, z - bz), goal, nearest)?;
        let goal = *route.last()?;
        let (sx, sz) = route[0];
        let corners = &route[1..route.len().min(25)];
        let end = route[route.len().min(25) - 1];
        self.game.destination = Some((end.0 as i32 + bx, end.1 as i32 + bz));
        self.out.op(opcode);
        // What a click on the map adds is part of the packet.
        self.out.p1(corners.len() as i32 * 2 + 5 + if opcode == MOVE_MINIMAPCLICK { 14 } else { 0 });
        self.out.p1(run as i32);
        self.out.p2(sx as i32 + bx);
        self.out.p2(sz as i32 + bz);
        for &(cx, cz) in corners {
            self.out.p1(cx as i32 - sx as i32);
            self.out.p1(cz as i32 - sz as i32);
        }
        Some((goal.0 as i32 + bx, goal.1 as i32 + bz))
    }

    fn approach(&mut self, tile: (i32, i32), goal: Goal) -> bool {
        self.walk(MOVE_OPCLICK, tile, goal, false, self.hurry).is_some()
    }

    /// Writes an interaction: opcode, what it is with, and what is used on it.
    fn interact(&mut self, ops: &Ops, verb: Verb, target: &[i32]) {
        self.game.ui.count_dialog = false;
        self.out.op(match verb {
            Verb::Op(n) => ops.0[(n.clamp(1, 5) - 1) as usize],
            Verb::Spell(_) => ops.1,
            Verb::Item { .. } => ops.2,
        });
        for &v in target {
            self.out.p2(v);
        }
        match verb {
            Verb::Op(_) => {}
            Verb::Spell(component) => self.out.p2(component as i32),
            Verb::Item { id, slot, component } => {
                for v in [id, slot, component] {
                    self.out.p2(v as i32);
                }
            }
        }
    }

    /// Interacts with an item on the ground. Like the other `use_` methods, this returns whether the
    /// target exists and can be walked to; the server gets the request as long as it exists.
    pub fn use_ground_item(&mut self, x: i32, z: i32, id: u16, verb: Verb) -> bool {
        let level = self.game.level;
        if !self.game.ground_items.iter().any(|i| (i.level, i.x, i.z, i.id) == (level, x, z, id)) {
            return false;
        }
        // An item can lie on a table, and is then picked up from beside it.
        let reachable = self.approach((x, z), Goal::Tile) || self.approach((x, z), Goal::Beside { width: 1, length: 1, blocked_sides: 0 });
        self.interact(&OBJ, verb, &[x, z, id as i32]);
        reachable
    }

    pub fn use_npc(&mut self, index: u16, verb: Verb) -> bool {
        let Some(tile) = self.game.npc(index).map(|n| n.entity.tile()) else { return false };
        let reachable = self.approach(tile, Goal::Beside { width: 1, length: 1, blocked_sides: 0 });
        self.interact(&NPC, verb, &[index as i32]);
        reachable
    }

    pub fn use_player(&mut self, index: u16, verb: Verb) -> bool {
        let Some(tile) = self.game.players.iter().find(|p| p.index == index).map(|p| p.entity.tile()) else { return false };
        let reachable = self.approach(tile, Goal::Beside { width: 1, length: 1, blocked_sides: 0 });
        self.interact(&PLAYER, verb, &[index as i32]);
        reachable
    }

    /// Interacts with a loc, given its south-west tile.
    pub fn use_loc(&mut self, x: i32, z: i32, id: u16, verb: Verb) -> bool {
        let Some(loc) = self.game.find_loc(x, z, id) else { return false };
        let Some(kind) = self.assets.config.locs.get(id as usize) else { return false };
        let goal = Goal::of_loc(kind, loc.shape, loc.angle);
        let reachable = self.approach((x, z), goal);
        self.interact(&LOC, verb, &[x, z, id as i32]);
        reachable
    }

    /// Interacts with an item in an inventory, by slot. Returns whether there is one.
    pub fn use_held(&mut self, component: u16, slot: u16, verb: Verb) -> bool {
        let Some(item) = self.item(component, slot) else { return false };
        self.interact(&HELD, verb, &[item as i32, slot as i32, component as i32]);
        true
    }

    /// Chooses an option (1 to 5) that an interface has for its items, such as withdrawing from a bank.
    pub fn inv_button(&mut self, component: u16, slot: u16, option: u8) -> bool {
        let Some(item) = self.item(component, slot) else { return false };
        self.game.ui.count_dialog = false;
        self.out.op(INV_BUTTON[(option.clamp(1, 5) - 1) as usize]);
        for v in [item, slot, component] {
            self.out.p2(v as i32);
        }
        true
    }

    fn item(&self, component: u16, slot: u16) -> Option<u16> {
        Some((*self.game.ui.inventory(component).get(slot as usize)?)?.id)
    }

    /// Moves an item to another slot, either swapping or inserting. With `replace`, what was there
    /// disappears; the interface decides that.
    pub fn inv_move(&mut self, component: u16, from: u16, to: u16, insert: bool, replace: bool) {
        if let Some(inv) = self.game.ui.inventories.get_mut(&component)
            && (from.max(to) as usize) < inv.len()
        {
            let (from, to) = (from as usize, to as usize);
            match insert {
                _ if replace => inv[to] = inv[from].take(),
                false => inv.swap(from, to),
                true if from < to => inv[from..=to].rotate_left(1),
                true => inv[to..=from].rotate_right(1),
            }
        }
        self.out.op(INV_BUTTOND);
        for v in [component, from, to] {
            self.out.p2(v as i32);
        }
        self.out.p1(insert as i32);
    }

    /// Clicks a button, whatever its kind. Returns false for components that aren't buttons.
    pub fn click(&mut self, component: u16) -> bool {
        let assets = self.assets.clone();
        let Some(c) = assets.interfaces.get(component) else { return false };
        match c.button {
            Button::None | Button::Target => return false,
            Button::Close => {
                self.close_modal();
                return true;
            }
            Button::Continue => return self.resume(component),
            Button::Ok | Button::Toggle | Button::Select => {}
        }
        self.game.ui.count_dialog = false;
        self.out.op(IF_BUTTON);
        self.out.p2(component as i32);
        // The client shows the result right away; the server confirms or corrects it later.
        if let Some(varp) = c.button_varp() {
            let old = self.game.varps.get(varp as usize).copied().unwrap_or(0);
            let new = match c.button {
                Button::Toggle => Some(1 - old),
                Button::Select => c.conditions.first().map(|c| c.operand as i32),
                _ => None,
            };
            if let (Some(new), Some(v)) = (new, self.game.varps.get_mut(varp as usize)) {
                *v = new;
                self.game.loc_revision += 1;
            }
        }
        true
    }

    /// Continues a dialogue. Only the first click counts until the server opens something else.
    pub fn resume(&mut self, component: u16) -> bool {
        if self.game.ui.resumed {
            return false;
        }
        self.game.ui.resumed = true;
        self.out.op(RESUME_PAUSEBUTTON);
        self.out.p2(component as i32);
        true
    }

    /// Continues whichever dialogue is open in the chat area, if it has a continue button.
    pub fn resume_chat(&mut self) -> bool {
        let button = self.game.ui.chat.and_then(|root| self.find_component(root, &|c| c.button == Button::Continue));
        button.is_some_and(|b| self.resume(b))
    }

    /// Text of a component as it is now, if it is a text.
    pub fn text(&self, component: u16) -> Option<&str> {
        let changed = self.game.ui.overrides.get(&component).and_then(|o| o.text.as_deref());
        changed.or_else(|| match &self.assets.interfaces.get(component)?.kind {
            Kind::Text { text, .. } => Some(text),
            _ => None,
        })
    }

    /// The texts in the open dialogue, with the component and button type of each.
    pub fn dialogue(&self) -> Vec<(u16, Button, &str)> {
        let Some(root) = self.game.ui.chat else { return Vec::new() };
        let inside = self.assets.interfaces.iter().filter(|(_, c)| c.layer == root);
        inside.filter_map(|(id, c)| Some((id, c.button, self.text(id)?))).filter(|t| !t.2.is_empty()).collect()
    }

    /// The buttons that show in an interface, with their text.
    pub fn buttons(&self, root: u16) -> Vec<(u16, &str)> {
        let mut found = Vec::new();
        self.collect_buttons(root, 0, &mut found);
        found
    }

    fn collect_buttons<'a>(&'a self, id: u16, depth: u8, found: &mut Vec<(u16, &'a str)>) {
        let Some(c) = self.assets.interfaces.get(id) else { return };
        let hidden = self.game.ui.overrides.get(&id).and_then(|o| o.hide).unwrap_or(matches!(c.kind, Kind::Layer { hide: true, .. }));
        if hidden || depth > 8 {
            return;
        }
        if !matches!(c.button, Button::None | Button::Target) {
            found.push((id, self.text(id).filter(|t| !t.is_empty()).unwrap_or(&c.button_text)));
        }
        c.children().iter().filter(|child| child.id != id).for_each(|child| self.collect_buttons(child.id, depth + 1, found));
    }

    /// Picks an answer in the open dialogue by its text. Returns false if it is not offered.
    pub fn choose(&mut self, answer: &str) -> bool {
        let found = self.dialogue().iter().find(|t| t.1 != Button::None && t.2 == answer).map(|t| t.0);
        found.is_some_and(|id| self.click(id))
    }

    /// First component inside `root` (included) that satisfies a condition, in drawing order.
    pub fn find_component(&self, root: u16, wanted: &dyn Fn(&lc_cache::interface::Component) -> bool) -> Option<u16> {
        let c = self.assets.interfaces.get(root)?;
        if wanted(c) {
            return Some(root);
        }
        c.children().iter().filter(|child| child.id != root).find_map(|child| self.find_component(child.id, wanted))
    }

    /// Answers a request for a number.
    pub fn enter_count(&mut self, count: i32) {
        self.game.ui.count_dialog = false;
        self.out.op(RESUME_P_COUNTDIALOG);
        self.out.p4(count);
    }

    /// Leaves a request for a number unanswered, as the client does when something else is clicked.
    pub fn cancel_count(&mut self) {
        self.game.ui.count_dialog = false;
    }

    /// Adds a line to the chat that only the player sees.
    pub fn notice(&mut self, text: &str) {
        self.message(MessageKind::Game, String::new(), text.into());
    }

    pub fn close_modal(&mut self) {
        self.out.op(CLOSE_MODAL);
        self.game.ui.open(None, None, None);
    }

    /// Opens the main interface that has a component with this client code. The client does this by
    /// itself for the welcome screen and for reporting abuse.
    pub(crate) fn open_own(&mut self, clientcode: u16) {
        self.game.ui.main = self.assets.interfaces.layer_with_code(clientcode);
        self.events.push_back(Event::Interfaces);
    }

    /// Opens the screen for reporting abuse, unless another interface is in the way.
    pub fn open_report(&mut self) -> bool {
        const REPORT_INPUT: u16 = 600;
        if self.game.ui.main.is_some() {
            return false;
        }
        self.close_modal();
        self.open_own(REPORT_INPUT);
        true
    }

    /// Remembers how far down a layer is scrolled.
    pub fn scroll(&mut self, component: u16, position: i32) {
        self.game.ui.entry(component as i32).scroll = Some(position);
    }

    /// Dismisses [`crate::Ui::tutorial_message`].
    pub fn dismiss_tutorial_message(&mut self) {
        self.game.ui.tutorial_message = None;
    }

    /// Shows a side tab. The tutorial wants to know when the one it flashes is clicked.
    pub fn select_tab(&mut self, tab: u8) {
        self.game.ui.active_tab = tab;
        if self.game.ui.flashing_tab == Some(tab) {
            self.game.ui.flashing_tab = None;
            self.out.op(TUT_CLICKSIDE);
            self.out.p1(tab as i32);
        }
    }

    /// How many characters of chat go out at once.
    pub fn longest_chat(&self) -> usize {
        if self.options.rs_sdk { 400 } else { 80 }
    }

    pub fn say(&mut self, message: &str) {
        self.say_styled(message, 0, 0);
    }

    pub fn say_styled(&mut self, message: &str, colour: u8, effect: u8) {
        let packed = text::pack_chat(message, self.longest_chat());
        self.out.op(MESSAGE_PUBLIC);
        self.out.sized(|w| {
            w.p1(colour as i32);
            w.p1(effect as i32);
            w.data.extend(&packed);
        });
        let shown = self.assets.words.filter(&text::unpack_chat(&packed));
        let until = self.now + 150;
        self.game.me.entity.say(shown.clone(), colour, effect, until);
        let name = self.game.me.name().to_owned();
        let kind = match self.game.staff_level {
            level @ 1..=2 => MessageKind::StaffPublic(level),
            _ => MessageKind::Public,
        };
        self.message(kind, name, shown);
        // Whoever talks wants to see the answers: "off" becomes "hide".
        if self.game.chat_modes[0] == 2 {
            self.set_chat_modes([3, self.game.chat_modes[1], self.game.chat_modes[2]]);
        }
    }

    pub fn message_friend(&mut self, name: &str, message: &str) {
        let packed = text::pack_chat(message, self.longest_chat());
        let hash = text::to_userhash(name);
        self.out.op(MESSAGE_PRIVATE);
        self.out.sized(|w| {
            w.p8(hash);
            w.data.extend(&packed);
        });
        self.message(MessageKind::PrivateTo, text::screen_name_of(hash), self.assets.words.filter(&text::unpack_chat(&packed)));
        if self.game.chat_modes[1] == 2 {
            self.set_chat_modes([self.game.chat_modes[0], 1, self.game.chat_modes[2]]);
        }
    }

    /// Public, private and trade filter.
    pub fn set_chat_modes(&mut self, modes: [u8; 3]) {
        self.game.chat_modes = modes;
        self.out.op(CHAT_SETMODE);
        self.out.data.extend(modes);
    }

    pub fn add_friend(&mut self, name: &str) -> bool {
        let hash = text::to_userhash(name);
        let g: &mut Game = &mut self.game;
        let limit = if g.members { 200 } else { 100 };
        let name = text::screen_name_of(hash);
        if hash == 0 {
            return false;
        }
        let refusal = if g.friends.len() >= limit {
            "Your friendlist is full. Max of 100 for free users, and 200 for members".into()
        } else if g.friends.iter().any(|f| f.hash == hash) {
            format!("{name} is already on your friend list")
        } else if g.ignores.contains(&hash) {
            format!("Please remove {name} from your ignore list first")
        } else if name == g.me.name() {
            return false;
        } else {
            String::new()
        };
        if !refusal.is_empty() {
            self.notice(&refusal);
            return false;
        }
        g.friends.push(Friend { hash, name, world: 0 });
        self.out.op(FRIENDLIST_ADD);
        self.out.p8(hash);
        true
    }

    pub fn remove_friend(&mut self, name: &str) -> bool {
        let hash = text::to_userhash(name);
        let Some(i) = self.game.friends.iter().position(|f| f.hash == hash) else { return false };
        self.game.friends.remove(i);
        self.out.op(FRIENDLIST_DEL);
        self.out.p8(hash);
        true
    }

    pub fn add_ignore(&mut self, name: &str) -> bool {
        let hash = text::to_userhash(name);
        let name = text::screen_name_of(hash);
        let g = &mut *self.game;
        if hash == 0 {
            return false;
        }
        let refusal = if g.ignores.len() >= 100 {
            "Your ignore list is full. Max of 100 hit".into()
        } else if g.ignores.contains(&hash) {
            format!("{name} is already on your ignore list")
        } else if g.friends.iter().any(|f| f.hash == hash) {
            format!("Please remove {name} from your friend list first")
        } else {
            String::new()
        };
        if !refusal.is_empty() {
            self.notice(&refusal);
            return false;
        }
        g.ignores.push(hash);
        self.out.op(IGNORELIST_ADD);
        self.out.p8(hash);
        true
    }

    pub fn remove_ignore(&mut self, name: &str) -> bool {
        let hash = text::to_userhash(name);
        let Some(i) = self.game.ignores.iter().position(|&h| h == hash) else { return false };
        self.game.ignores.remove(i);
        self.out.op(IGNORELIST_DEL);
        self.out.p8(hash);
        true
    }

    /// Reports a player for breaking a rule (0 to 11). Moderators can also mute.
    pub fn report(&mut self, name: &str, rule: u8, mute: bool) {
        self.close_modal();
        self.out.op(SEND_SNAPSHOT);
        self.out.p8(text::to_userhash(name));
        self.out.p1(rule as i32);
        self.out.p1(mute as i32);
    }

    /// Sends a `::` command, without the colons.
    pub fn command(&mut self, command: &str) {
        self.out.op(CLIENT_CHEAT);
        self.out.sized(|w| w.pstr(command));
    }

    /// Asks to log out. The server refuses for a while after combat.
    pub fn logout(&mut self) -> bool {
        let button = self.assets.interfaces.iter().find(|(_, c)| c.clientcode == LOGOUT_CODE).map(|(id, _)| id);
        let Some(button) = button else { return false };
        self.out.op(IF_BUTTON);
        self.out.p2(button as i32);
        true
    }
}
