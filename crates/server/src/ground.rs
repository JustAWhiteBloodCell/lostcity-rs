//! What lies and stands around: scenery ("locs") and items on the ground ("objs"), zone by zone, along with
//! what clients have to hear about them.

use crate::{
    arena::{Arena, Id},
    coord::{self, Coord, in_zone, zone_index},
    route::Collision,
    types::Types,
};
use lc_io::Writer;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    sync::Arc,
};

/// Stands for everybody where the name of one player could be.
pub const EVERYBODY: i64 = -1;
/// How long something dropped stays hidden from others.
const REVEAL: i32 = 100;
/// How many objs a zone holds before the oldest that was dropped has to go.
const ZONE_OBJS: usize = 129;
/// How long scripts can still look at what is gone.
const REMEMBER: i32 = 1000;

pub type LocId = Id<Loc>;
pub type ObjId = Id<Obj>;

/// What a loc looks like.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Form {
    pub kind: i32,
    pub shape: i32,
    pub angle: i32,
}

pub struct Loc {
    pub at: Coord,
    pub width: i32,
    pub length: i32,
    /// What it always goes back to.
    pub base: Form,
    pub form: Form,
    life: Life,
}

pub struct Obj {
    pub at: Coord,
    pub kind: i32,
    pub count: i32,
    /// The only player who sees it, or everybody.
    pub receiver: i64,
    /// Ticks until everybody sees it, or -1.
    reveal: i32,
    /// When its count changed last.
    pub last_change: i32,
    life: Life,
}

struct Life {
    /// Part of the map: it comes back, where others go for good.
    fixed: bool,
    active: bool,
    timer: i32,
    /// When the timer was set last.
    set: i32,
    turn: Option<u64>,
}

impl Life {
    fn new(fixed: bool) -> Self {
        Life { fixed, active: false, timer: -1, set: -1, turn: None }
    }
}

impl Loc {
    pub fn is_active(&self) -> bool {
        self.life.active
    }
    pub fn is_fixed(&self) -> bool {
        self.life.fixed
    }
    pub fn is_changed(&self) -> bool {
        self.form != self.base
    }
}

impl Obj {
    pub fn is_fixed(&self) -> bool {
        self.life.fixed
    }
    /// Whether it is there for anyone.
    pub fn is_active(&self) -> bool {
        self.life.active && self.count > 0
    }
    /// Whether it is there for this player.
    pub fn is_for(&self, player: i64) -> bool {
        self.is_active() && (self.reveal == -1 || self.receiver == player)
    }
}

/// Something that happened in a zone, as the protocol tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    LocAddChange { at: i32, form: Form },
    LocDel { at: i32, form: Form },
    LocAnim { at: i32, form: Form, seq: i32 },
    /// A player becomes part of a loc. `sides` are east, south, west and north from the loc.
    LocMerge { at: i32, form: Form, start: i32, end: i32, slot: i32, sides: [i32; 4] },
    ObjAdd { at: i32, obj: i32, count: i32 },
    ObjDel { at: i32, obj: i32 },
    ObjCount { at: i32, obj: i32, from: i32, to: i32 },
    ObjReveal { at: i32, obj: i32, count: i32, slot: i32 },
    MapAnim { at: i32, spotanim: i32, height: i32, delay: i32 },
    MapProjAnim { at: i32, dx: i32, dz: i32, shot: Shot },
}

/// A projectile on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shot {
    /// 0 for a tile, `nid + 1` for an npc and `-slot - 1` for a player.
    pub target: i32,
    pub spotanim: i32,
    pub from_height: i32,
    pub to_height: i32,
    pub start: i32,
    pub end: i32,
    pub peak: i32,
    pub arc: i32,
}

impl Message {
    pub fn opcode(&self) -> u8 {
        match self {
            Message::LocMerge { .. } => 83,
            Message::LocAnim { .. } => 106,
            Message::ObjDel { .. } => 71,
            Message::ObjReveal { .. } => 176,
            Message::LocAddChange { .. } => 90,
            Message::MapProjAnim { .. } => 87,
            Message::LocDel { .. } => 194,
            Message::ObjCount { .. } => 117,
            Message::MapAnim { .. } => 233,
            Message::ObjAdd { .. } => 60,
        }
    }

    /// Everything after the opcode.
    pub fn write(&self, w: &mut Writer) {
        let form = |w: &mut Writer, at: i32, f: Form| {
            w.p1(at);
            w.p1(f.shape << 2 | f.angle & 3);
        };
        let count = |v: i32| v.min(65535);
        match *self {
            Message::LocAddChange { at, form: f } => {
                form(w, at, f);
                w.p2(f.kind);
            }
            Message::LocDel { at, form: f } => form(w, at, f),
            Message::LocAnim { at, form: f, seq } => {
                form(w, at, f);
                w.p2(seq);
            }
            Message::LocMerge { at, form: f, start, end, slot, sides } => {
                form(w, at, f);
                [f.kind, start, end, slot].into_iter().for_each(|v| w.p2(v));
                sides.into_iter().for_each(|v| w.p1(v));
            }
            Message::ObjAdd { at, obj, count: n } => {
                w.p1(at);
                w.p2(obj);
                w.p2(count(n));
            }
            Message::ObjDel { at, obj } => {
                w.p1(at);
                w.p2(obj);
            }
            Message::ObjCount { at, obj, from, to } => {
                w.p1(at);
                [obj, count(from), count(to)].into_iter().for_each(|v| w.p2(v));
            }
            Message::ObjReveal { at, obj, count: n, slot } => {
                w.p1(at);
                [obj, count(n), slot].into_iter().for_each(|v| w.p2(v));
            }
            Message::MapAnim { at, spotanim, height, delay } => {
                w.p1(at);
                w.p2(spotanim);
                w.p1(height);
                w.p2(delay);
            }
            Message::MapProjAnim { at, dx, dz, shot } => {
                [at, dx, dz].into_iter().for_each(|v| w.p1(v));
                w.p2(shot.target);
                w.p2(shot.spotanim);
                w.p1(shot.from_height);
                w.p1(shot.to_height);
                w.p2(shot.start);
                w.p2(shot.end);
                w.p1(shot.peak);
                w.p1(shot.arc);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Thing {
    Loc(LocId),
    Obj(ObjId),
}

struct Event {
    /// Everybody near gets it in one packet, where others are for some only.
    shared: bool,
    receiver: i64,
    of: Option<Thing>,
    message: Message,
}

#[derive(Default)]
pub struct Zone {
    /// Who is here, in the order they came: players by slot, npcs by nid.
    pub players: Vec<i32>,
    pub npcs: Vec<i32>,
    locs: Vec<LocId>,
    objs: Vec<ObjId>,
    events: Vec<Event>,
    /// This tick's shared events as clients get them.
    pub shared: Vec<u8>,
}

pub struct Ground {
    types: Arc<Types>,
    pub collision: Collision,
    pub locs: Arena<Loc>,
    pub objs: Arena<Obj>,
    zones: HashMap<u32, Zone>,
    /// Zones where something happened in this tick.
    busy: BTreeSet<u32>,
    /// Zones with players in them.
    lively: BTreeSet<u32>,
    /// Whose timers run, in the order that they were started.
    turns: BTreeMap<u64, Thing>,
    last_turn: u64,
    gone: VecDeque<(i32, Thing)>,
    pub tick: i32,
    /// The slot of everybody who plays, by the hash of their name.
    pub slots: HashMap<i64, i32>,
    pub multiway: HashSet<u32>,
}

impl Ground {
    pub fn new(types: Arc<Types>) -> Self {
        Ground {
            types,
            collision: Collision::new(),
            locs: Arena::default(),
            objs: Arena::default(),
            zones: HashMap::new(),
            busy: BTreeSet::new(),
            lively: BTreeSet::new(),
            turns: BTreeMap::new(),
            last_turn: 0,
            gone: VecDeque::new(),
            tick: 0,
            slots: HashMap::new(),
            multiway: HashSet::new(),
        }
    }

    pub fn set_types(&mut self, types: Arc<Types>) {
        self.types = types;
    }
    pub fn zone(&self, index: u32) -> Option<&Zone> {
        self.zones.get(&index)
    }
    fn zone_of(&mut self, at: Coord) -> &mut Zone {
        self.zones.entry(at.zone()).or_default()
    }

    pub fn enter_player(&mut self, at: Coord, slot: i32) {
        self.zone_of(at).players.push(slot);
        self.lively.insert(at.zone());
    }
    pub fn leave_player(&mut self, at: Coord, slot: i32) {
        let zone = self.zone_of(at);
        zone.players.retain(|&s| s != slot);
        if zone.players.is_empty() {
            self.lively.remove(&at.zone());
        }
    }
    pub fn enter_npc(&mut self, at: Coord, nid: i32) {
        self.zone_of(at).npcs.push(nid);
    }
    pub fn leave_npc(&mut self, at: Coord, nid: i32) {
        self.zone_of(at).npcs.retain(|&n| n != nid);
    }
    /// Whether a player is in some zone at most `radius` zones away.
    pub fn players_near(&self, at: Coord, radius: i32) -> bool {
        self.lively.iter().any(|&zone| {
            let c = coord::zone_corner(zone);
            c.level == at.level && ((c.x >> 3) - (at.x >> 3)).abs() <= radius && ((c.z >> 3) - (at.z >> 3)).abs() <= radius
        })
    }

    /// Things last longer in a world with fewer players.
    pub fn scale(&self, ticks: i32) -> i32 {
        let players = self.slots.len().min(2000) as i64;
        ((4000 - players) * ticks as i64 / 4000) as i32
    }

    fn life(&mut self, thing: Thing) -> &mut Life {
        match thing {
            Thing::Loc(id) => &mut self.locs[id].life,
            Thing::Obj(id) => &mut self.objs[id].life,
        }
    }

    /// Starts its timer, or stops it without a positive number of ticks.
    fn set_timer(&mut self, thing: Thing, ticks: i32) {
        let (tick, turn) = (self.tick, self.last_turn + 1);
        let life = self.life(thing);
        life.set = tick;
        let old = life.turn.take();
        life.timer = if ticks > 0 { ticks } else { -1 };
        if ticks > 0 {
            life.turn = Some(turn);
        }
        if let Some(old) = old {
            self.turns.remove(&old);
        }
        if ticks > 0 {
            self.last_turn = turn;
            self.turns.insert(turn, thing);
        }
    }

    fn event(&mut self, zone: u32, shared: bool, receiver: i64, of: Option<Thing>, message: Message) {
        self.zones.entry(zone).or_default().events.push(Event { shared, receiver, of, message });
        self.busy.insert(zone);
    }
    fn forget_events(&mut self, zone: u32, of: Thing) {
        if let Some(zone) = self.zones.get_mut(&zone) {
            zone.events.retain(|e| e.of != Some(of));
        }
    }

    // Scenery

    fn block(&mut self, id: LocId, add: bool) {
        let loc = &self.locs[id];
        let t = self.types.locs.at(loc.form.kind);
        if t.blockwalk {
            let (f, at) = (loc.form, loc.at);
            self.collision.change_loc(f.shape, f.angle, t.blockrange, t.width, t.length, t.active, at.x, at.z, at.level, add);
        }
    }

    fn loc_event(&mut self, id: LocId, message: impl FnOnce(i32, Form) -> Message) {
        let loc = &self.locs[id];
        let message = message(in_zone(loc.at.x, loc.at.z), loc.form);
        self.event(loc.at.zone(), true, EVERYBODY, Some(Thing::Loc(id)), message);
    }

    /// Puts down a loc that the map has always had.
    pub fn place_loc(&mut self, at: Coord, form: Form) -> LocId {
        let t = self.types.locs.at(form.kind);
        let life = Life { active: true, ..Life::new(true) };
        let id = self.locs.add(Loc { at, width: t.width, length: t.length, base: form, form, life });
        self.zone_of(at).locs.push(id);
        id
    }

    pub fn add_loc(&mut self, at: Coord, form: Form, ticks: i32) -> LocId {
        let t = self.types.locs.at(form.kind);
        let id = self.locs.add(Loc { at, width: t.width, length: t.length, base: form, form, life: Life::new(false) });
        self.zone_of(at).locs.push(id);
        self.show_loc(id, ticks);
        id
    }

    fn show_loc(&mut self, id: LocId, ticks: i32) {
        self.block(id, true);
        let loc = &mut self.locs[id];
        loc.form = loc.base;
        loc.life.active = true;
        self.loc_event(id, |at, form| Message::LocAddChange { at, form });
        self.set_timer(Thing::Loc(id), ticks);
    }

    fn move_to_end(&mut self, id: LocId) {
        let at = self.locs[id].at;
        let locs = &mut self.zone_of(at).locs;
        locs.retain(|&l| l != id);
        locs.push(id);
    }

    pub fn change_loc(&mut self, id: LocId, form: Form, ticks: i32) {
        let Some(loc) = self.locs.get(id) else { return };
        let (fixed, active) = (loc.life.fixed, loc.life.active);
        if !fixed && !active {
            return;
        }
        if active {
            self.block(id, false);
        }
        let loc = &mut self.locs[id];
        loc.form = form;
        loc.life.active = true;
        let lasting = loc.is_changed() || !fixed;
        self.block(id, true);
        self.move_to_end(id);
        self.loc_event(id, |at, form| Message::LocAddChange { at, form });
        self.set_timer(Thing::Loc(id), if lasting { ticks } else { -1 });
    }

    fn revert_loc(&mut self, id: LocId) {
        self.block(id, false);
        let loc = &mut self.locs[id];
        loc.form = loc.base;
        self.block(id, true);
        self.move_to_end(id);
        self.loc_event(id, |at, form| Message::LocAddChange { at, form });
        self.set_timer(Thing::Loc(id), -1);
    }

    pub fn remove_loc(&mut self, id: LocId, ticks: i32) {
        if !self.locs.get(id).is_some_and(Loc::is_active) {
            return;
        }
        self.block(id, false);
        self.locs[id].life.active = false;
        let (at, fixed) = (self.locs[id].at, self.locs[id].life.fixed);
        if fixed {
            self.move_to_end(id);
        } else {
            self.zone_of(at).locs.retain(|&l| l != id);
            self.gone.push_back((self.tick, Thing::Loc(id)));
        }
        self.forget_events(at.zone(), Thing::Loc(id));
        self.loc_event(id, |at, form| Message::LocDel { at, form });
        self.set_timer(Thing::Loc(id), if fixed { ticks } else { -1 });
    }

    pub fn anim_loc(&mut self, id: LocId, seq: i32) {
        self.loc_event(id, |at, form| Message::LocAnim { at, form, seq });
    }

    pub fn merge_loc(&mut self, id: LocId, slot: i32, start: i32, end: i32, south_east: Coord, north_west: Coord) {
        let c = self.locs[id].at;
        let sides = [south_east.x - c.x, south_east.z - c.z, north_west.x - c.x, north_west.z - c.z];
        self.loc_event(id, |at, form| Message::LocMerge { at, form, start, end, slot, sides });
    }

    /// The locs of a zone that are there now.
    pub fn locs_in(&self, zone: u32) -> impl DoubleEndedIterator<Item = LocId> {
        self.zones.get(&zone).into_iter().flat_map(|z| &z.locs).copied().filter(|&id| self.locs[id].is_active())
    }
    /// Also those that are gone for now.
    pub fn all_locs_in(&self, zone: u32) -> impl Iterator<Item = LocId> {
        self.zones.get(&zone).into_iter().flat_map(|z| &z.locs).copied()
    }
    pub fn locs_at(&self, at: Coord) -> impl Iterator<Item = LocId> {
        self.locs_in(at.zone()).filter(move |&id| self.locs[id].at == at)
    }
    pub fn find_loc(&self, at: Coord, kind: i32) -> Option<LocId> {
        self.locs_at(at).find(|&id| self.locs[id].form.kind == kind)
    }

    // Items

    pub fn place_obj(&mut self, at: Coord, kind: i32, count: i32) -> ObjId {
        let life = Life { active: true, ..Life::new(true) };
        let id = self.objs.add(Obj { at, kind, count, receiver: EVERYBODY, reveal: -1, last_change: -1, life });
        self.zone_of(at).objs.push(id);
        id
    }

    /// Drops something for one player, or for everybody. It may join a pile, which is then the answer.
    pub fn add_obj(&mut self, at: Coord, kind: i32, count: i32, receiver: i64, ticks: i32) -> ObjId {
        if self.types.objs.at(kind).stackable {
            let pile = self.objs_at(at).find(|&id| self.objs[id].receiver == receiver && self.objs[id].kind == kind);
            if let Some(id) = pile.filter(|&id| !self.objs[id].life.fixed)
                && let Some(sum) = self.objs[id].count.checked_add(count)
            {
                self.change_obj(id, sum);
                self.objs[id].life.timer = ticks;
                return id;
            }
        }
        let zone = at.zone();
        if self.zone_of(at).objs.len() >= ZONE_OBJS {
            let oldest = self.zones[&zone].objs.iter().copied().find(|&id| !self.objs[id].life.fixed);
            if let Some(id) = oldest {
                self.remove_obj(id, 0);
            }
        }
        let id = self.objs.add(Obj { at, kind, count, receiver: EVERYBODY, reveal: -1, last_change: -1, life: Life::new(false) });
        self.zone_of(at).objs.push(id);
        self.show_obj(id, receiver, ticks);
        id
    }

    fn show_obj(&mut self, id: ObjId, receiver: i64, ticks: i32) {
        let obj = &mut self.objs[id];
        obj.life.active = true;
        obj.receiver = receiver;
        obj.reveal = if receiver == EVERYBODY { -1 } else { REVEAL };
        let shared = obj.life.fixed || receiver == EVERYBODY;
        let message = Message::ObjAdd { at: in_zone(obj.at.x, obj.at.z), obj: obj.kind, count: obj.count };
        let zone = obj.at.zone();
        self.event(zone, shared, receiver, Some(Thing::Obj(id)), message);
        self.set_timer(Thing::Obj(id), ticks);
    }

    fn reveal_obj(&mut self, id: ObjId) {
        let obj = &mut self.objs[id];
        let t = self.types.objs.at(obj.kind);
        obj.last_change = -1;
        obj.reveal = -1;
        if !t.tradeable || t.members && !self.types.members {
            // Nobody else ever sees it, though anybody might take it now.
            return;
        }
        let receiver = std::mem::replace(&mut obj.receiver, EVERYBODY);
        let slot = self.slots.get(&receiver).copied().unwrap_or(0);
        let message = Message::ObjReveal { at: in_zone(obj.at.x, obj.at.z), obj: obj.kind, count: obj.count, slot };
        let zone = obj.at.zone();
        self.event(zone, true, receiver, Some(Thing::Obj(id)), message);
    }

    pub fn change_obj(&mut self, id: ObjId, count: i32) {
        let tick = self.tick;
        let obj = &mut self.objs[id];
        let from = std::mem::replace(&mut obj.count, count);
        obj.last_change = tick;
        let message = Message::ObjCount { at: in_zone(obj.at.x, obj.at.z), obj: obj.kind, from, to: count };
        let (zone, receiver) = (obj.at.zone(), obj.receiver);
        self.event(zone, false, receiver, Some(Thing::Obj(id)), message);
    }

    pub fn remove_obj(&mut self, id: ObjId, ticks: i32) {
        let Some(obj) = self.objs.get_mut(id).filter(|o| o.life.active) else { return };
        obj.life.active = false;
        let (at, fixed, receiver) = (obj.at, obj.life.fixed, obj.receiver);
        // What was dropped in this very tick has not been seen by anyone.
        let seen = obj.life.set != self.tick;
        let message = Message::ObjDel { at: in_zone(at.x, at.z), obj: obj.kind };
        if !fixed {
            self.zone_of(at).objs.retain(|&o| o != id);
            self.gone.push_back((self.tick, Thing::Obj(id)));
        }
        self.busy.insert(at.zone());
        self.forget_events(at.zone(), Thing::Obj(id));
        if seen {
            self.event(at.zone(), fixed || receiver == EVERYBODY, receiver, Some(Thing::Obj(id)), message);
        }
        let ticks = if ticks > 0 && fixed { self.scale(ticks).max(1) } else { -1 };
        self.set_timer(Thing::Obj(id), ticks);
    }

    pub fn objs_in(&self, zone: u32) -> impl DoubleEndedIterator<Item = ObjId> {
        self.zones.get(&zone).into_iter().flat_map(|z| &z.objs).copied().filter(|&id| self.objs[id].is_active())
    }
    pub fn objs_at(&self, at: Coord) -> impl Iterator<Item = ObjId> {
        self.objs_in(at.zone()).filter(move |&id| self.objs[id].at == at)
    }
    /// One that this player can see.
    pub fn find_obj(&self, at: Coord, kind: i32, player: i64) -> Option<ObjId> {
        self.objs_at(at).find(|&id| self.objs[id].kind == kind && matches!(self.objs[id].receiver, EVERYBODY) | (self.objs[id].receiver == player))
    }

    // Neither

    pub fn anim_map(&mut self, at: Coord, spotanim: i32, height: i32, delay: i32) {
        self.event(at.zone(), true, EVERYBODY, None, Message::MapAnim { at: in_zone(at.x, at.z), spotanim, height, delay });
    }
    pub fn shoot(&mut self, from: Coord, x: i32, z: i32, shot: Shot) {
        let message = Message::MapProjAnim { at: in_zone(from.x, from.z), dx: x - from.x, dz: z - from.z, shot };
        self.event(from.zone(), true, EVERYBODY, None, message);
    }

    // The tick

    /// Lets things come back, go away and be revealed, and then packs what happened for clients.
    pub fn turn(&mut self) {
        let turns: Vec<Thing> = self.turns.values().copied().collect();
        for thing in turns {
            if let Thing::Obj(id) = thing {
                let obj = &mut self.objs[id];
                if obj.reveal > -1 {
                    obj.reveal -= 1;
                    if obj.reveal == 0 {
                        self.reveal_obj(id);
                    }
                }
            }
            let life = self.life(thing);
            life.timer -= 1;
            let (timer, fixed, active) = (life.timer, life.fixed, life.active);
            if timer > 0 {
                continue;
            }
            match thing {
                Thing::Loc(id) if timer == 0 && !fixed && active => self.remove_loc(id, 0),
                Thing::Loc(id) if timer == 0 && active && self.locs[id].is_changed() => self.revert_loc(id),
                Thing::Loc(id) if timer == 0 && fixed && !active => self.show_loc(id, 0),
                Thing::Obj(id) if timer == 0 && !fixed && active => self.remove_obj(id, 0),
                Thing::Obj(id) if timer == 0 && fixed && !active => self.show_obj(id, EVERYBODY, 0),
                _ => self.set_timer(thing, -1),
            }
        }
        for index in &self.busy {
            let zone = self.zones.entry(*index).or_default();
            let mut w = Writer::default();
            for event in zone.events.iter().filter(|e| e.shared) {
                w.p1(event.message.opcode() as i32);
                event.message.write(&mut w);
            }
            zone.shared = w.data;
        }
    }

    /// Forgets what happened, once every client has heard of it.
    pub fn clean_up(&mut self) {
        for index in std::mem::take(&mut self.busy) {
            if let Some(zone) = self.zones.get_mut(&index) {
                zone.events.clear();
                zone.shared.clear();
            }
        }
        while let Some(&(when, thing)) = self.gone.front()
            && self.tick - when > REMEMBER
        {
            self.gone.pop_front();
            match thing {
                Thing::Loc(id) => drop(self.locs.remove(id)),
                Thing::Obj(id) => drop(self.objs.remove(id)),
            }
        }
    }

    /// Everything that a client without memory of a zone must be told, leaving out what this tick's events say.
    pub fn whole_zone(&self, zone: u32, player: i64) -> Vec<Message> {
        let Some(zone) = self.zones.get(&zone) else { return Vec::new() };
        let told = |id: ObjId| {
            zone.events.iter().filter(|e| e.of == Some(Thing::Obj(id))).any(|e| match e.message {
                Message::ObjDel { .. } => true,
                Message::ObjAdd { .. } => e.receiver == EVERYBODY || e.receiver == player,
                Message::ObjReveal { .. } => e.receiver != player,
                _ => false,
            })
        };
        let mut out = Vec::new();
        for &id in &zone.objs {
            let obj = &self.objs[id];
            if obj.life.active && (obj.receiver == EVERYBODY || obj.receiver == player) && !told(id) {
                out.push(Message::ObjAdd { at: in_zone(obj.at.x, obj.at.z), obj: obj.kind, count: obj.count });
            }
        }
        for &id in &zone.locs {
            let loc = &self.locs[id];
            if loc.life.set == self.tick {
                continue;
            }
            let (at, form) = (in_zone(loc.at.x, loc.at.z), loc.form);
            match (loc.life.fixed, loc.life.active) {
                (false, true) => out.push(Message::LocAddChange { at, form }),
                (true, false) => out.push(Message::LocDel { at, form }),
                (true, true) if loc.is_changed() => out.push(Message::LocAddChange { at, form }),
                _ => {}
            }
        }
        out
    }

    /// What happened in a zone that is not in its shared packet, or nothing if nothing did at all.
    pub fn own_events(&self, zone: u32, player: i64) -> Option<Vec<&Message>> {
        let events = &self.zones.get(&zone)?.events;
        let mine = events.iter().filter(|e| !e.shared && (e.receiver == EVERYBODY || e.receiver == player));
        (!events.is_empty()).then(|| mine.map(|e| &e.message).collect())
    }

    /// How many zones, locs and objs there are.
    pub fn totals(&self) -> [usize; 3] {
        [self.zones.len(), self.zones.values().map(|z| z.locs.len()).sum(), self.zones.values().map(|z| z.objs.len()).sum()]
    }

    pub fn is_multiway(&self, at: Coord) -> bool {
        self.multiway.contains(&zone_index(at.x, at.z, at.level))
    }
}
