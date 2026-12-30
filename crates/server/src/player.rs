//! A player: everything about them that does not need the rest of the world.

use crate::{
    coord::Coord,
    inventory::{Inventory, Item},
    queue::Queue,
    save::Character,
    script::Script,
    socket::{Packet, Socket, to_client as out},
    stats,
    types::{BlockWalk, Types, Val, kind},
    walker::{Pathing, Target, Walker, player_mask as mask},
    world::Run,
};
use lc_io::Writer;
use std::{
    collections::{BTreeSet, HashMap},
    ops::{Deref, DerefMut},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Normal,
    /// Waits like others, but first closes whatever interface is open.
    Strong,
    /// Forgotten as soon as the player does something else.
    Weak,
    /// Its first argument says what happens to it at logout: 0 for right away, 1 for never.
    Long,
}

/// A script that waits for its turn.
pub struct Queued {
    pub kind: Kind,
    pub script: Arc<Script>,
    pub args: Vec<Val>,
    pub delay: i32,
}

pub struct Timer {
    pub soft: bool,
    pub script: Arc<Script>,
    pub args: Vec<Val>,
    pub interval: i32,
    pub clock: i32,
}

/// An inventory that is shown in some component.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub inv: i32,
    pub com: i32,
    /// Whose it is, or -1 for the world's.
    pub owner: i32,
    /// The client has yet to hear of any of it.
    pub fresh: bool,
}

/// Where the camera should be, or look.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub moves: bool,
    pub at: Coord,
    pub height: i32,
    pub speed: i32,
    pub multiplier: i32,
}

/// Which interfaces are open on top of the usual ones.
pub mod modal {
    pub const MAIN: u8 = 1;
    pub const CHAT: u8 = 2;
    pub const SIDE: u8 = 4;
    pub const TUTORIAL: u8 = 8;
}

/// Who did how much damage. Whoever did most gets the loot.
#[derive(Default)]
pub struct Heroes(Vec<(i64, i32)>);

impl Heroes {
    const MOST: usize = 16;

    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn add(&mut self, who: i64, points: i32) {
        if points < 1 {
            return;
        }
        let full = self.0.len() >= Self::MOST;
        match self.0.iter_mut().find(|h| h.0 == who) {
            Some(hero) => hero.1 = hero.1.saturating_add(points),
            None if !full => self.0.push((who, points)),
            None => {}
        }
    }
    pub fn first(&self) -> Option<i64> {
        let mut all = self.0.clone();
        all.resize(Self::MOST, (-1, 0));
        sort(&mut all);
        Some(all[0].0).filter(|&h| h != -1)
    }
}

/// The original's own way to sort, which decides who comes first with equal points.
fn sort(all: &mut [(i64, i32)]) {
    let high = all.len() - 1;
    // Whether an index is odd counts from the start of the whole list, so parts are passed as ranges.
    fn part(all: &mut [(i64, i32)], low: usize, high: usize) {
        let middle = (low + high) / 2;
        all.swap(middle, high);
        let pivot = all[high].1;
        let mut count = low;
        for at in low..high {
            if pivot - all[at].1 < (at & 1) as i32 {
                all.swap(at, count);
                count += 1;
            }
        }
        all.swap(high, count);
        if count > low + 1 {
            part(all, low, count - 1);
        }
        if count + 1 < high {
            part(all, count + 1, high);
        }
    }
    part(all, 0, high);
}

/// What a client has been told about others nearby.
pub struct Around {
    /// Slots and nids, in the order that they appeared.
    pub players: Vec<i32>,
    pub npcs: Vec<i32>,
    /// When those looked the way that it knows, by slot.
    pub looks: HashMap<i32, i32>,
    pub view: i32,
    pub since_resize: i32,
}

impl Default for Around {
    fn default() -> Self {
        Around { players: Vec::new(), npcs: Vec::new(), looks: HashMap::new(), view: crate::info::VIEW, since_resize: 0 }
    }
}

/// What staff can read back about how somebody uses the mouse.
#[derive(Default)]
pub struct Tracking {
    pub active: bool,
    pub data: Writer,
}

pub struct Player {
    walker: Walker,
    pub data: Character,
    /// As accounts have it, such as `some_one`.
    pub name: String,
    /// The same as a number.
    pub hash: i64,
    /// As others see it, such as `Some One`.
    pub display: String,
    pub uid: i32,
    pub session: String,
    pub socket: Option<Socket>,

    pub var_texts: HashMap<i32, String>,
    pub run: bool,
    pub temp_run: bool,
    pub weight: i32,
    pub combat: i32,
    pub skill: i32,
    pub headicons: i32,
    pub staff: i32,
    pub members: bool,
    pub messages: i32,
    pub low_memory: bool,
    pub reconnecting: bool,
    pub muted_until: Option<i64>,
    /// 0 for everybody, 1 for not implemented, 2 for nobody.
    pub visibility: i32,
    pub heroes: Heroes,

    pub queue: Queue<Queued>,
    pub weak_queue: Queue<Queued>,
    pub engine_queue: Queue<Queued>,
    pub timers: Vec<Timer>,
    /// A script that waits for this player, and the number of that script even while it runs.
    pub script: Option<Box<Run>>,
    pub script_id: u64,
    /// Buttons that wake that script.
    pub resume_buttons: Vec<i32>,
    /// A script has the player to itself.
    pub protect: bool,
    /// What a script picked as the target to come after the one it was about.
    pub next_target: Option<Target>,

    pub last_item: i32,
    pub last_slot: i32,
    pub last_use_item: i32,
    pub last_use_slot: i32,
    pub last_target_slot: i32,
    pub last_com: i32,

    pub modals: u8,
    pub main: i32,
    pub chatbox: i32,
    pub side: i32,
    pub tutorial: i32,
    pub overlay: i32,
    /// The above, as the client has them.
    told_modals: [i32; 3],
    told_overlay: i32,
    pub refresh_modal: bool,
    pub refresh_close: bool,
    pub close_requested: bool,
    pub tabs: [i32; 14],
    pub shown: Vec<Shown>,
    pub cameras: Vec<Camera>,

    pub told_xp: [i32; stats::COUNT],
    pub told_levels: [i32; stats::COUNT],
    pub told_energy: i32,

    /// The middle of the map that the client has loaded.
    pub origin: (i32, i32),
    pub active_zones: BTreeSet<u32>,
    pub loaded_zones: BTreeSet<u32>,
    pub last_map_zone: i32,
    pub last_zone: i32,
    pub around: Around,

    pub appearance_inv: i32,
    pub appearance: Vec<u8>,
    pub last_appearance: i32,
    /// Standing, turning, walking, walking back, left and right, and running.
    pub stance: [i32; 7],
    pub npc_look: i32,
    pub anim_protect: bool,
    /// Colour, effect, rights and the packed text.
    pub chat: Option<(i32, i32, i32, Vec<u8>)>,
    pub chat_log: Option<String>,

    pub allow_design: bool,
    pub afk_event: bool,
    pub tracking: Tracking,

    /// Walked or clicked on something in this tick.
    pub user_path: bool,
    pub op_called: bool,
    pub move_click: bool,
    pub social_protect: bool,
    pub report_protect: bool,

    pub request_logout: bool,
    pub request_idle_logout: bool,
    pub logging_out: bool,
    pub prevent_logout: Option<String>,
    pub prevent_logout_until: i32,
    pub last_response: i32,
    pub last_connected: i32,
}

impl Deref for Player {
    type Target = Walker;
    fn deref(&self) -> &Walker {
        &self.walker
    }
}
impl DerefMut for Player {
    fn deref_mut(&mut self) -> &mut Walker {
        &mut self.walker
    }
}

impl Player {
    pub fn new(name: &str, data: Character, socket: Option<Socket>, client_routes: bool, tick: i32) -> Self {
        let hash = lc_io::text::to_userhash(name);
        let name = lc_io::text::from_userhash(hash);
        let at = Coord { level: data.level, x: data.x, z: data.z };
        let pathing = if client_routes { Pathing::Naive } else { Pathing::Smart };
        Player {
            walker: Walker::new(false, at, 1, BlockWalk::Player, pathing),
            display: lc_io::text::to_screen_name(&name),
            uid: -1,
            session: socket.as_ref().map_or("headless".into(), |s| s.session.clone()),
            socket,
            var_texts: HashMap::new(),
            run: false,
            temp_run: false,
            weight: 0,
            combat: stats::combat_level(&data.base),
            skill: 0,
            headicons: 0,
            staff: 0,
            members: true,
            messages: 0,
            low_memory: false,
            reconnecting: false,
            muted_until: None,
            visibility: 0,
            heroes: Heroes::default(),
            queue: Queue::default(),
            weak_queue: Queue::default(),
            engine_queue: Queue::default(),
            timers: Vec::new(),
            script: None,
            script_id: 0,
            resume_buttons: Vec::new(),
            protect: false,
            next_target: None,
            last_item: -1,
            last_slot: -1,
            last_use_item: -1,
            last_use_slot: -1,
            last_target_slot: -1,
            last_com: -1,
            modals: 0,
            main: -1,
            chatbox: -1,
            side: -1,
            tutorial: -1,
            overlay: -1,
            told_modals: [-1; 3],
            told_overlay: -1,
            refresh_modal: false,
            refresh_close: false,
            close_requested: false,
            tabs: [-1; 14],
            shown: Vec::new(),
            cameras: Vec::new(),
            told_xp: [-1; stats::COUNT],
            told_levels: [-1; stats::COUNT],
            told_energy: -1,
            origin: (-1, -1),
            active_zones: BTreeSet::new(),
            loaded_zones: BTreeSet::new(),
            last_map_zone: -1,
            last_zone: -1,
            around: Around::default(),
            appearance_inv: -1,
            appearance: Vec::new(),
            last_appearance: 0,
            stance: [-1; 7],
            npc_look: -1,
            anim_protect: false,
            chat: None,
            chat_log: None,
            allow_design: false,
            afk_event: false,
            tracking: Tracking::default(),
            user_path: false,
            op_called: false,
            move_click: false,
            social_protect: false,
            report_protect: false,
            request_logout: false,
            request_idle_logout: false,
            logging_out: false,
            prevent_logout: None,
            prevent_logout_until: -1,
            last_response: tick,
            last_connected: tick,
            data,
            name,
            hash,
        }
    }

    pub fn slot(&self) -> i32 {
        self.walker.index
    }
    pub fn save(&mut self, types: &Types) -> Vec<u8> {
        let at = self.walker.at;
        (self.data.x, self.data.z, self.data.level) = (at.x, at.z, at.level);
        self.data.save(types)
    }

    /// Others cannot do anything to somebody who hides, or is on the way out.
    pub fn is_valid(&self) -> bool {
        !self.logging_out && self.visibility == 0 && self.active
    }
    pub fn has_modal(&self) -> bool {
        self.modals & (modal::MAIN | modal::CHAT) != 0
    }
    pub fn busy(&self) -> bool {
        self.delayed || self.has_modal()
    }
    pub fn can_access(&self, shutdown: bool) -> bool {
        // Once the world is going down, everybody has to get out.
        shutdown || !self.protect && !self.busy()
    }

    // Packets

    pub fn send(&mut self, packet: Packet, body: impl FnOnce(&mut Writer)) {
        if let Some(socket) = &mut self.socket {
            socket.write(packet, body);
        }
    }
    /// Packets of numbers of two bytes only.
    pub fn send_shorts(&mut self, packet: Packet, values: &[i32]) {
        self.send(packet, |w| values.iter().for_each(|&v| w.p2(v)));
    }
    pub fn message(&mut self, text: &str) {
        // Its length has to fit in a byte.
        let text: String = text.chars().take(254).collect();
        self.send(out::MESSAGE_GAME, |w| w.pstr(&text));
    }
    pub fn message_lines(&mut self, types: &Types, text: &str) {
        for line in text.split('\n') {
            for part in types.fonts[1].split(line, 456) {
                self.message(&part);
            }
        }
    }
    pub fn unset_map_flag(&mut self) {
        self.path.clear();
        self.send(out::UNSET_MAP_FLAG, |_| {});
    }
    /// `kind` is 1 for an npc, 2 to 6 for a tile, 10 for a player and -1 for nothing.
    pub fn hint(&mut self, kind: i32, a: i32, b: i32, height: i32) {
        self.send(out::HINT_ARROW, |w| {
            w.p1(kind);
            w.p2(a);
            w.p2(b);
            w.p1(height);
        });
    }
    /// Says goodbye and hangs up.
    pub fn disconnect(&mut self) {
        self.send(out::LOGOUT, |_| {});
        if let Some(mut socket) = self.socket.take() {
            socket.close();
        }
    }

    // Variables

    pub fn var(&self, id: i32) -> i32 {
        usize::try_from(id).ok().and_then(|id| self.data.vars.get(id)).copied().unwrap_or(0)
    }
    pub fn set_var(&mut self, types: &Types, id: i32, value: i32) {
        let Some(t) = types.varps.get(id) else { return };
        if t.kind == kind::STRING {
            return;
        }
        self.data.vars[id as usize] = value;
        if t.transmit {
            self.send_var(id, value);
        }
    }
    pub fn send_var(&mut self, id: i32, value: i32) {
        if i8::try_from(value).is_ok() {
            self.send(out::VARP_SMALL, |w| {
                w.p2(id);
                w.p1(value);
            });
        } else {
            self.send(out::VARP_LARGE, |w| {
                w.p2(id);
                w.p4(value);
            });
        }
    }
    pub fn send_all_vars(&mut self, types: &Types) {
        self.send(out::RESET_CLIENT_VARCACHE, |_| {});
        for (id, t) in types.varps.iter().filter(|(_, t)| t.transmit) {
            // Texts have never been sent as such.
            let value = if t.kind == kind::STRING { 0 } else { self.var(id) };
            self.send_var(id, value);
        }
    }
    pub fn varbit(&self, types: &Types, id: i32) -> i32 {
        types.varbits.get(id).map_or(0, |b| b.get(self.var(b.varp)))
    }
    pub fn set_varbit(&mut self, types: &Types, id: i32, value: i32) {
        if let Some(b) = types.varbits.get(id) {
            self.set_var(types, b.varp, b.set(self.var(b.varp), value));
        }
    }
    pub fn set_run(&mut self, types: &Types, value: i32) {
        self.run = value != 0;
        self.set_var(types, types.run, value);
    }

    // Looks

    pub fn rebuild_appearance(&mut self, inv: i32) {
        self.appearance_inv = inv;
        self.masks |= mask::APPEARANCE;
    }
    pub fn update_combat(&mut self) {
        let level = stats::combat_level(&self.data.base);
        if std::mem::replace(&mut self.combat, level) != level {
            self.rebuild_appearance(self.appearance_inv);
        }
    }
    pub fn animate(&mut self, types: &Types, anim: i32, delay: i32) {
        if !self.anim_protect {
            self.play_anim(&types.seqs, anim, delay);
        }
    }
    /// Packs what somebody looks like for the update packets.
    pub fn pack_appearance(&mut self, types: &Types, worn: Option<&Inventory>, tick: i32) {
        let mut w = Writer::default();
        w.p1(self.data.gender);
        w.p1(self.headicons);
        let covered: Vec<i32> = worn.iter().flat_map(|i| i.items()).filter_map(|i| types.objs.get(i.obj)).flat_map(|t| [t.wearpos2, t.wearpos3]).collect();
        if self.npc_look != -1 {
            w.p2(-1);
            w.p2(self.npc_look);
        } else {
            for slot in 0..12 {
                if covered.contains(&(slot as i32)) {
                    w.p1(0);
                } else if let Some(item) = worn.and_then(|i| i.get(slot)) {
                    w.p2(0x200 + item.obj);
                } else {
                    let part = [None, None, None, None, Some(2), None, Some(3), Some(5), Some(0), Some(4), Some(6), Some(1)][slot];
                    match part.map(|p: usize| self.data.body[p]) {
                        Some(look) if look != -1 => w.p2(0x100 + look),
                        _ => w.p1(0),
                    }
                }
            }
        }
        self.data.colours.iter().for_each(|&c| w.p1(c));
        self.stance.iter().for_each(|&a| w.p2(a));
        w.p8(self.hash);
        w.p1(self.combat);
        w.p2(self.skill);
        self.appearance = w.data;
        self.last_appearance = tick;
    }

    /// Takes damage, and says so. Nobody loses more than they have.
    pub fn hit(&mut self, damage: i32, kind: i32) {
        let left = self.data.levels[stats::HITPOINTS] as i32;
        let damage = damage.min(left);
        self.data.levels[stats::HITPOINTS] = (left - damage) as u8;
        self.show_hit(damage, kind);
    }

    // Interfaces

    pub fn is_visible(&self, types: &Types, com: i32) -> bool {
        let Some(c) = types.interfaces.get(com as usize) else { return false };
        let root = c.layer as i32;
        [self.main, self.chatbox, self.side, self.tutorial].contains(&root) || self.tabs.contains(&root)
    }
    fn displace(&mut self, modal: u8) -> bool {
        let open = self.modals & modal != 0;
        if open {
            self.send(out::IF_CLOSE, |_| {});
            self.modals &= !modal;
        }
        open
    }
    fn opened(&mut self, modals: u8) {
        self.modals |= modals;
        self.refresh_modal = true;
        self.drop_dialog();
    }
    /// Forgets a script that waits for something to be typed or clicked.
    pub fn drop_dialog(&mut self) {
        use crate::vm::Status::{CountDialog, PauseButton};
        if self.script.as_ref().is_some_and(|s| matches!(s.status, CountDialog | PauseButton)) {
            self.script = None;
            self.script_id = 0;
            self.resume_buttons.clear();
        }
    }
    pub fn open_main(&mut self, com: i32) {
        if self.displace(modal::CHAT) {
            self.chatbox = -1;
        }
        if self.displace(modal::SIDE) {
            self.side = -1;
        }
        self.main = com;
        self.opened(modal::MAIN);
    }
    // What these two forget is not what they close, but the original has always done it this way.
    pub fn open_chat(&mut self, com: i32) {
        self.displace(modal::MAIN);
        self.displace(modal::SIDE);
        self.chatbox = com;
        self.opened(modal::CHAT);
    }
    pub fn open_side(&mut self, com: i32) {
        if self.displace(modal::MAIN) {
            self.chatbox = -1;
        }
        self.displace(modal::CHAT);
        self.side = com;
        self.opened(modal::SIDE);
    }
    pub fn open_main_side(&mut self, main: i32, side: i32) {
        if self.displace(modal::CHAT) {
            self.chatbox = -1;
        }
        (self.main, self.side) = (main, side);
        self.opened(modal::MAIN | modal::SIDE);
    }
    pub fn open_tutorial(&mut self, com: i32) {
        self.send_shorts(out::TUT_OPEN, &[com]);
        self.modals |= modal::TUTORIAL;
        self.tutorial = com;
    }
    pub fn open_overlay(&mut self, types: &Types, com: i32) {
        if self.overlay == com {
            return;
        }
        if com == -1 {
            self.stop_showing_in(types, self.overlay);
        }
        self.overlay = com;
    }
    pub fn set_tab(&mut self, com: i32, tab: i32) {
        if let Some(at) = usize::try_from(tab).ok().and_then(|t| self.tabs.get_mut(t)) {
            *at = com;
        }
        self.send(out::IF_SETTAB, |w| {
            w.p2(com);
            w.p1(tab);
        });
    }
    /// Tells the client what opened and closed.
    pub fn send_modals(&mut self) {
        let now = [self.main, self.chatbox, self.side];
        if now != self.told_modals || self.refresh_close {
            if self.refresh_close {
                self.send(out::IF_CLOSE, |_| {});
            }
            self.refresh_close = false;
            self.told_modals = now;
        }
        if std::mem::take(&mut self.refresh_modal) {
            let is = |m: u8| self.modals & m != 0;
            if is(modal::MAIN) && is(modal::SIDE) {
                self.send_shorts(out::IF_OPENMAIN_SIDE, &[self.main, self.side]);
            } else if is(modal::MAIN) {
                self.send_shorts(out::IF_OPENMAIN, &[self.main]);
            } else if is(modal::CHAT) {
                self.send_shorts(out::IF_OPENCHAT, &[self.chatbox]);
            } else if is(modal::SIDE) {
                self.send_shorts(out::IF_OPENSIDE, &[self.side]);
            }
        }
        if self.overlay != self.told_overlay {
            self.send_shorts(out::IF_OPENOVERLAY, &[self.overlay]);
            self.told_overlay = self.overlay;
        }
    }

    // Inventories in interfaces

    pub fn show_inv(&mut self, inv: i32, com: i32, owner: i32) {
        if self.shown.iter().any(|s| s.inv == inv && s.com == com) {
            return;
        }
        self.shown.retain(|s| s.com != com);
        self.shown.push(Shown { inv, com, owner, fresh: true });
    }
    pub fn stop_showing(&mut self, com: i32) {
        if let Some(at) = self.shown.iter().position(|s| s.com == com) {
            self.shown.remove(at);
            self.send_shorts(out::UPDATE_INV_STOP_TRANSMIT, &[com]);
        }
    }
    pub fn stop_showing_in(&mut self, types: &Types, root: i32) {
        if root == -1 {
            return;
        }
        // One right after another that goes is overlooked, as it has always been.
        let mut at = 0;
        while let Some(shown) = self.shown.get(at) {
            let com = shown.com;
            if types.interfaces.get(com as usize).is_some_and(|c| c.layer as i32 == root) {
                self.stop_showing(com);
            }
            at += 1;
        }
    }
    pub fn send_inv(&mut self, types: &Types, com: i32, inv: &Inventory) {
        let room = types.interfaces.get(com as usize).map_or(0, |c| c.width * c.height);
        let used = inv.slots().iter().take(room.max(0) as usize).rposition(Option::is_some).map_or(0, |last| last + 1);
        self.send(out::UPDATE_INV_FULL, |w| {
            w.p2(com);
            w.p2(used as i32);
            inv.slots()[..used].iter().for_each(|&item| put_item(w, item));
        });
    }
    pub fn send_slots(&mut self, com: i32, inv: &Inventory, slots: impl Iterator<Item = usize>) {
        self.send(out::UPDATE_INV_PARTIAL, |w| {
            w.p2(com);
            for slot in slots {
                if slot < 128 { w.p1(slot as i32) } else { w.p2(slot as i32 + 32768) }
                put_item(w, inv.get(slot));
            }
        });
    }
    pub fn weigh(&mut self, types: &Types) {
        let carried = self.data.invs.iter().filter(|i| types.invs.at(i.kind).runweight).flat_map(|i| i.items());
        self.weight = carried.filter_map(|i| types.objs.get(i.obj).filter(|t| !t.stackable).map(|t| t.weight.wrapping_mul(i.count))).fold(0, i32::wrapping_add);
    }

    pub fn send_stats(&mut self) {
        for stat in 0..stats::COUNT {
            let (xp, level) = (self.data.xp[stat], self.data.levels[stat] as i32);
            if self.told_xp[stat] != xp || self.told_levels[stat] != level {
                self.send_stat(stat);
                (self.told_xp[stat], self.told_levels[stat]) = (xp, level);
            }
        }
        if self.data.energy != self.told_energy {
            self.send_energy();
            self.told_energy = self.data.energy;
        }
    }
    pub fn send_stat(&mut self, stat: usize) {
        let (xp, level) = (self.data.xp[stat], self.data.levels[stat] as i32);
        self.send(out::UPDATE_STAT, |w| {
            w.p1(stat as i32);
            w.p4(xp / 10);
            w.p1(level);
        });
    }
    pub fn send_energy(&mut self) {
        let energy = self.data.energy / 100;
        self.send(out::UPDATE_RUNENERGY, |w| w.p1(energy));
    }

    // Being away from the keyboard

    pub fn is_afk(&self) -> bool {
        self.data.last_afk_zone == 1000
    }
    pub fn update_afk_zones(&mut self) {
        self.data.last_afk_zone = (self.data.last_afk_zone + 1).min(1000);
        let at = self.walker.at;
        let inside = self.data.afk_zones.iter().any(|&zone| {
            let c = Coord::unpack(zone);
            (c.x..c.x + 21).contains(&at.x) && (c.z..c.z + 21).contains(&at.z)
        });
        if inside {
            return;
        }
        let zone = crate::coord::pack(0, at.x - 10, at.z - 10);
        let jumped = self.speed == crate::walker::Speed::Instant && self.jump;
        self.data.afk_zones[1] = if jumped { zone } else { self.data.afk_zones[0] };
        self.data.afk_zones[0] = zone;
        self.data.last_afk_zone = 0;
    }
    pub fn in_wilderness(&self) -> bool {
        let at = self.walker.at;
        (2944..3392).contains(&at.x) && ((3520..6400).contains(&at.z) || (9920..12800).contains(&at.z))
    }
}

fn put_item(w: &mut Writer, item: Option<Item>) {
    let Some(item) = item else {
        w.p2(0);
        w.p1(0);
        return;
    };
    w.p2(item.obj + 1);
    w.p1(item.count.min(255));
    if item.count >= 255 {
        w.p4(item.count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heroes() {
        let mut h = Heroes::default();
        assert_eq!(h.first(), None);
        h.add(5, 0);
        assert_eq!(h.first(), None);
        h.add(5, 3);
        h.add(6, 4);
        h.add(5, 2);
        assert_eq!(h.first(), Some(5));
        (0..30).for_each(|i| h.add(100 + i, 4));
        assert_eq!(h.first(), Some(5));
    }
}
