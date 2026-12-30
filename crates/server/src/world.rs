//! The world: everybody and everything in it, and what happens in a tick.

use crate::{
    arena::Arena,
    config::Config,
    coord::Coord,
    ground::{Ground, LocId, ObjId},
    inventory::Inventory,
    map::Spawn,
    npc::Npc,
    orders::Order,
    player::{Kind, Player, Queued, modal},
    queue::Queue,
    script::{Script, Scripts},
    socket::to_client as out,
    stats,
    trigger,
    types::{Prey, Scope, Types, Val, kind},
    vm::{State, Status},
    walker::{NpcId, PlayerId, Speed, Spot, Target},
};
use lc_cache::words::WordFilter;
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    time::{Duration, Instant},
};

/// How long a tick takes.
pub const TICK: Duration = Duration::from_millis(600);
/// The highest slot that a player gets, plus one.
const SLOTS: usize = 2047;
const NIDS: usize = 16384;
/// How long scripts can still look at who is gone.
const REMEMBER: i32 = 1000;
const STOCK_RATE: i32 = 100;
const SAVE_RATE: i32 = 1500;
const CHECK_IN_RATE: i32 = 50;
const AFK_RATE: i32 = 500;
const NO_CONNECTION: i32 = 50;
const NO_RESPONSE: i32 = 100;
/// How long before a shutdown nobody can log in any more.
const SOON: i32 = 50;
const RETRY_SAVE: Duration = Duration::from_secs(15);

pub type Run = State<Ctx>;

/// Which of the things that a script is about have been set, in bits. The second of each kind is the next bit.
pub mod pointer {
    pub const PLAYER: u16 = 1;
    pub const PROTECTED: u16 = 1 << 2;
    pub const NPC: u16 = 1 << 4;
    pub const LOC: u16 = 1 << 6;
    pub const OBJ: u16 = 1 << 8;
}

/// What a script looks through one by one. It cannot be kept until another tick.
pub struct Search<T> {
    pub tick: i32,
    pub found: VecDeque<T>,
    pub filter: Filter,
}

#[derive(Clone, Copy)]
pub struct Filter {
    pub at: Coord,
    /// -1 for a search that takes everything in a zone.
    pub distance: i32,
    pub vis: crate::types::Vis,
    pub kind: i32,
    pub category: i32,
    /// Only what can be attacked.
    pub attackable: bool,
}

/// What a script is about.
pub struct Ctx {
    pub id: u64,
    pub trigger: i32,
    pub who: Option<Target>,
    pub players: [Option<PlayerId>; 2],
    pub npcs: [Option<NpcId>; 2],
    pub locs: [Option<LocId>; 2],
    pub objs: [Option<ObjId>; 2],
    pub pointers: u16,
    pub last_int: i32,
    pub player_search: Option<Search<PlayerId>>,
    pub npc_search: Option<Search<NpcId>>,
    pub loc_search: Option<Search<LocId>>,
    pub obj_search: Option<Search<ObjId>>,
}

impl Ctx {
    pub fn set(&mut self, target: Target, second: usize) {
        self.pointers |= match target {
            Target::Player(id) => {
                self.players[second] = Some(id);
                pointer::PLAYER
            }
            Target::Npc(id) => {
                self.npcs[second] = Some(id);
                pointer::NPC
            }
            Target::Loc(id) => {
                self.locs[second] = Some(id);
                pointer::LOC
            }
            Target::Obj(id) => {
                self.objs[second] = Some(id);
                pointer::OBJ
            }
        } << second;
    }
    pub fn has(&self, pointer: u16, second: usize) -> bool {
        self.pointers & pointer << second != 0
    }
}

struct Waiting {
    script: Box<Run>,
    tick: i32,
}

struct Delayed {
    at: Coord,
    obj: i32,
    count: i32,
    receiver: i64,
    ticks: i32,
    delay: i32,
}

/// Somebody who left, until their save is known to be safe.
struct Leaving {
    save: Arc<[u8]>,
    tried: Option<Instant>,
}

/// How long the parts of the last tick took, in the order that they ran, and what went over the network.
#[derive(Clone, Default, Debug)]
pub struct Stats {
    pub parts: Vec<(&'static str, Duration)>,
    pub total: Duration,
    pub bytes_in: usize,
    pub bytes_out: usize,
}

pub struct World {
    pub types: Arc<Types>,
    pub scripts: Arc<Scripts>,
    pub config: Arc<Config>,
    pub words: Arc<WordFilter>,
    pub ground: Ground,
    pub players: Arena<Player>,
    pub npcs: Arena<Npc>,
    pub slots: Vec<Option<PlayerId>>,
    pub nids: Vec<Option<NpcId>>,
    last_nid: usize,
    pub npc_count: usize,
    /// Everybody who plays, in the order of their turns.
    turns: BTreeMap<(u8, u64), PlayerId>,
    pub new_players: Vec<PlayerId>,
    /// Inventories that belong to nobody, such as shops.
    pub invs: Vec<Inventory>,
    pub vars: Vec<i32>,
    pub var_texts: HashMap<i32, String>,
    queue: Queue<Waiting>,
    /// Scripts of npcs that came or went.
    npc_events: Queue<(NpcId, Arc<Script>)>,
    late_objs: Queue<Delayed>,
    gone: VecDeque<(i32, Target)>,
    leaving: BTreeMap<String, Leaving>,
    pub tick: i32,
    pub shutdown_tick: Option<i32>,
    /// Nobody is left and everything is saved.
    pub finished: bool,
    serial: u64,
    /// For whoever keeps accounts, friends and logs.
    pub orders: Vec<Order>,
    pub wealth: Vec<crate::orders::Wealth>,
    pub messages_sent: i32,
    /// How long a tick takes at the moment.
    pub pace: Duration,
    pub stats: Stats,
}

impl World {
    pub fn new(types: Arc<Types>, scripts: Arc<Scripts>, words: Arc<WordFilter>, config: Arc<Config>, ground: Ground, spawns: &[Spawn]) -> Self {
        let mut world = World {
            invs: types.invs.iter().filter(|(_, t)| t.scope == Scope::Shared).map(|(id, _)| Inventory::new(&types, id)).collect(),
            vars: types.varss.iter().map(|(_, v)| if matches!(v.kind, kind::INT | kind::STRING) { 0 } else { -1 }).collect(),
            types,
            scripts,
            words,
            config,
            ground,
            players: Arena::default(),
            npcs: Arena::default(),
            slots: vec![None; SLOTS + 1],
            nids: vec![None; NIDS],
            last_nid: NIDS - 1,
            npc_count: 0,
            turns: BTreeMap::new(),
            new_players: Vec::new(),
            var_texts: HashMap::new(),
            queue: Queue::default(),
            npc_events: Queue::default(),
            late_objs: Queue::default(),
            gone: VecDeque::new(),
            leaving: BTreeMap::new(),
            tick: 0,
            shutdown_tick: None,
            finished: false,
            serial: 0,
            orders: Vec::new(),
            wealth: Vec::new(),
            messages_sent: 0,
            pace: TICK,
            stats: Stats::default(),
        };
        for spawn in spawns {
            let npc = Npc::new(&world.types, spawn.at, spawn.kind, true);
            world.add_npc(npc, -1);
        }
        world
    }

    // Who is there

    pub fn everybody(&self) -> Vec<PlayerId> {
        self.turns.values().copied().collect()
    }
    pub fn player_count(&self) -> usize {
        self.turns.len()
    }
    pub fn player_in(&self, slot: i32) -> Option<PlayerId> {
        *self.slots.get(usize::try_from(slot).ok()?)?
    }
    pub fn player_by_uid(&self, uid: i32) -> Option<PlayerId> {
        self.player_in(uid & 0x7ff).filter(|&id| self.players[id].uid == uid)
    }
    pub fn player_by_hash(&self, hash: i64) -> Option<PlayerId> {
        self.player_in(*self.ground.slots.get(&hash)?)
    }
    /// Also those who are about to join.
    pub fn player_named(&self, name: &str) -> Option<PlayerId> {
        let hash = lc_io::text::to_userhash(name);
        self.player_by_hash(hash).or_else(|| self.new_players.iter().copied().find(|&id| self.players[id].hash == hash))
    }
    pub fn npc_in(&self, nid: i32) -> Option<NpcId> {
        *self.nids.get(usize::try_from(nid).ok()?)?
    }
    pub fn npc_by_uid(&self, uid: i32) -> Option<NpcId> {
        self.npc_in(uid & 0xffff).filter(|&id| self.npcs[id].kind == uid >> 16 & 0xffff)
    }

    /// Where something is, even if it is gone.
    pub fn spot(&self, target: Target) -> Spot {
        use crate::route::Area;
        match target {
            Target::Player(id) => self.players[id].spot(),
            Target::Npc(id) => self.npcs[id].spot(),
            Target::Loc(id) => {
                let loc = &self.ground.locs[id];
                Spot { level: loc.at.level, area: Area::new(loc.at.x, loc.at.z, loc.width, loc.length) }
            }
            Target::Obj(id) => {
                let at = self.ground.objs[id].at;
                Spot { level: at.level, area: Area::tile(at.x, at.z) }
            }
        }
    }
    /// What something is now, or -1 for players.
    pub fn kind_of(&self, target: Target) -> i32 {
        match target {
            Target::Player(_) => -1,
            Target::Npc(id) => self.npcs[id].kind,
            Target::Loc(id) => self.ground.locs[id].form.kind,
            Target::Obj(id) => self.ground.objs[id].kind,
        }
    }
    pub fn category_of(&self, target: Target) -> i32 {
        let kind = self.kind_of(target);
        match target {
            Target::Player(_) => -1,
            Target::Npc(_) => self.types.npcs.at(kind).category,
            Target::Loc(_) => self.types.locs.at(kind).category,
            Target::Obj(_) => self.types.objs.at(kind).category,
        }
    }
    /// Whether something can still be interacted with, by a certain player or by anybody.
    pub fn is_valid(&self, target: Target, by: Option<i64>) -> bool {
        match target {
            Target::Player(id) => self.players.get(id).is_some_and(Player::is_valid),
            Target::Npc(id) => self.npcs.get(id).is_some_and(Npc::is_valid),
            Target::Loc(id) => self.ground.locs.get(id).is_some_and(|l| l.is_active()),
            Target::Obj(id) => self.ground.objs.get(id).is_some_and(|o| by.map_or_else(|| o.is_active(), |by| o.is_for(by))),
        }
    }

    pub fn is_free(&self, x: i32, z: i32) -> bool {
        self.ground.collision.limits.as_ref().is_none_or(|zones| zones.contains(&crate::coord::zone_index(x, z, 0)))
    }

    // Shutting down

    pub fn is_shutdown(&self) -> bool {
        self.shutdown_tick.is_some_and(|t| self.tick >= t)
    }
    pub fn shutdown_soon(&self) -> bool {
        self.shutdown_tick.is_some_and(|t| self.tick >= t - SOON)
    }
    pub fn shut_down_in(&mut self, ticks: i32) {
        self.shutdown_tick = Some(self.tick + ticks);
        println!("The server shuts down in {} seconds", ticks.max(0) as u64 * 600 / 1000);
        for id in self.everybody() {
            self.players[id].send_shorts(out::UPDATE_REBOOT_TIMER, &[ticks]);
        }
    }
    pub fn broadcast(&mut self, text: &str) {
        for id in self.everybody() {
            self.players[id].message_lines(&self.types, text);
        }
    }

    // Inventories

    pub fn shared_inv(&mut self, kind: i32) -> &mut Inventory {
        let at = self.invs.iter().position(|i| i.kind == kind).unwrap_or_else(|| {
            self.invs.push(Inventory::new(&self.types, kind));
            self.invs.len() - 1
        });
        &mut self.invs[at]
    }
    /// An inventory as this player has it, which may be one that everybody shares.
    pub fn inv(&mut self, player: PlayerId, kind: i32) -> Option<&mut Inventory> {
        if self.types.invs.get(kind)?.scope == Scope::Shared {
            return Some(self.shared_inv(kind));
        }
        Some(self.players[player].data.inv(&self.types, kind))
    }
    /// The inventory that a component shows to this player.
    pub fn shown_inv(&mut self, player: PlayerId, com: i32) -> Option<&mut Inventory> {
        let shown = *self.players[player].shown.iter().find(|s| s.com == com)?;
        if shown.owner == -1 {
            return Some(self.shared_inv(shown.inv));
        }
        let owner = self.player_by_uid(shown.owner)?;
        self.inv(owner, shown.inv)
    }

    // Scripts

    pub fn can_access(&self, id: PlayerId) -> bool {
        self.players[id].can_access(self.is_shutdown())
    }

    /// Gets a script ready to run about one thing, and maybe another.
    pub fn prepare(&mut self, script: &Arc<Script>, who: Option<Target>, other: Option<Target>, args: &[Val]) -> Box<Run> {
        self.serial += 1;
        let mut ctx = Ctx {
            id: self.serial,
            trigger: script.trigger(),
            who,
            players: [None; 2],
            npcs: [None; 2],
            locs: [None; 2],
            objs: [None; 2],
            pointers: 0,
            last_int: 0,
            player_search: None,
            npc_search: None,
            loc_search: None,
            obj_search: None,
        };
        if let Some(who) = who {
            ctx.set(who, 0);
        }
        if let Some(other) = other {
            let same = who.is_some_and(|who| std::mem::discriminant(&who) == std::mem::discriminant(&other));
            ctx.set(other, same as usize);
        }
        Box::new(State::new(script.clone(), args, ctx))
    }

    /// Runs a script until it ends or waits, and tells whoever it was about if it fails.
    pub fn execute(&mut self, run: &mut Run) -> Status {
        let (types, scripts) = (self.types.clone(), self.scripts.clone());
        let lines = match run.run(&scripts, &types, self) {
            Ok(status) => return status,
            Err(lines) => lines,
        };
        let subject = match run.context.who {
            Some(Target::Player(id)) => {
                let p = &mut self.players[id];
                if self.config.debug && !self.config.production {
                    lines.iter().for_each(|line| p.message_lines(&types, line));
                } else {
                    p.message("Something went wrong.");
                }
                if self.config.production {
                    p.send(out::LOGOUT, |_| {});
                    p.logging_out = true;
                }
                format!("Player {}: ", p.name)
            }
            Some(Target::Npc(id)) => {
                let subject = format!("NPC {} (nid {}): ", types.npcs.name(self.npcs[id].kind), self.npcs[id].nid());
                if self.config.production {
                    self.remove_npc(id, 0);
                }
                subject
            }
            _ => String::new(),
        };
        eprintln!("{subject}{}", lines.join("\n"));
        Status::Aborted
    }

    fn release_protected(&mut self, run: &mut Run) {
        for second in 0..2 {
            if run.context.has(pointer::PROTECTED, second)
                && let Some(id) = run.context.players[second]
            {
                run.context.pointers &= !(pointer::PROTECTED << second);
                self.players[id].protect = false;
            }
        }
    }

    /// Runs a script about a player. `None` if they had to have the player to themselves but could not.
    pub(crate) fn run_for(&mut self, id: PlayerId, run: &mut Run, protect: bool, force: bool) -> Option<Status> {
        let p = &mut self.players[id];
        if !force && protect && (p.protect || p.delayed) {
            return None;
        }
        if protect {
            run.context.pointers |= pointer::PROTECTED;
            p.protect = true;
        }
        let status = self.execute(run);
        if protect {
            self.players[id].protect = false;
        }
        self.release_protected(run);
        Some(status)
    }

    /// Keeps a script until what it waits for has happened.
    fn suspend(&mut self, mut run: Box<Run>, protect: Option<bool>) {
        let second = run.operand() as usize & 1;
        match run.status {
            Status::WorldSuspended => {
                let delay = run.int();
                self.queue.push(Waiting { script: run, tick: self.tick + delay + 1 });
            }
            Status::NpcSuspended => {
                if let Some(id) = run.context.npcs[second] {
                    let npc = &mut self.npcs[id];
                    npc.script_id = run.context.id;
                    npc.script = Some(run);
                }
            }
            _ => {
                if let Some(id) = run.context.players[second] {
                    let p = &mut self.players[id];
                    if let Some(protect) = protect {
                        p.protect = protect;
                    }
                    p.script_id = run.context.id;
                    p.script = Some(run);
                }
            }
        }
    }

    /// Runs a script about a player and does what has to follow from how it ended.
    pub fn play(&mut self, id: PlayerId, mut run: Box<Run>, protect: bool, force: bool) {
        let p = &mut self.players[id];
        let own = p.script_id == run.context.id;
        if own && p.modals & modal::MAIN == 0 {
            p.weak_queue.clear();
        }
        let serial = run.context.id;
        let Some(status) = self.run_for(id, &mut run, protect, force) else {
            if own {
                self.players[id].script = Some(run);
            }
            return;
        };
        if !matches!(status, Status::Finished | Status::Aborted) {
            self.suspend(run, Some(protect));
            return;
        }
        let p = &mut self.players[id];
        if p.script_id == serial {
            p.script = None;
            p.script_id = 0;
            p.resume_buttons.clear();
            if p.modals & modal::MAIN == 0 {
                self.close_modal(id, false);
            }
        }
    }
    /// The same for a script that has yet to start.
    pub fn play_new(&mut self, id: PlayerId, script: &Arc<Script>, other: Option<Target>, args: &[Val], protect: bool) {
        let run = self.prepare(script, Some(Target::Player(id)), other, args);
        self.play(id, run, protect, false);
    }
    /// Goes on with a script that waited for something the player did or for a delay.
    pub fn resume(&mut self, id: PlayerId) {
        if let Some(run) = self.players[id].script.take() {
            self.play(id, run, true, true);
        }
    }

    /// Runs a script about an npc and does what has to follow from how it ended.
    pub fn play_npc(&mut self, id: NpcId, mut run: Box<Run>) {
        let serial = run.context.id;
        let status = self.execute(&mut run);
        if matches!(status, Status::Finished | Status::Aborted) {
            let npc = &mut self.npcs[id];
            if npc.script_id == serial {
                npc.script = None;
                npc.script_id = 0;
            }
            self.release_protected(&mut run);
        } else {
            // Waiting comes first in the original, but nothing can run in between.
            let mut keep = run;
            let players = keep.context.players;
            let pointers = keep.context.pointers;
            keep.context.pointers &= !(pointer::PROTECTED | pointer::PROTECTED << 1);
            self.suspend(keep, None);
            for (second, player) in players.into_iter().enumerate() {
                if pointers & pointer::PROTECTED << second != 0
                    && let Some(player) = player
                {
                    self.players[player].protect = false;
                }
            }
        }
    }

    pub fn close_modal(&mut self, id: PlayerId, clear_weak: bool) {
        let p = &mut self.players[id];
        if clear_weak {
            p.weak_queue.clear();
        }
        if !p.delayed {
            p.protect = false;
        }
        p.drop_dialog();
        if std::mem::take(&mut p.modals) == 0 {
            return;
        }
        let open: [fn(&mut Player) -> &mut i32; 3] = [|p| &mut p.main, |p| &mut p.chatbox, |p| &mut p.side];
        for modal in open {
            let com = *modal(&mut self.players[id]);
            if com == -1 {
                continue;
            }
            if let Some(script) = self.scripts.find(trigger::IF_CLOSE, com, -1).cloned() {
                self.play_new(id, &script, None, &[], false);
            }
            let p = &mut self.players[id];
            let com = *modal(p);
            p.stop_showing_in(&self.types, com);
            *modal(p) = -1;
        }
        self.players[id].refresh_close = true;
    }

    pub fn close_tutorial(&mut self, id: PlayerId) {
        let com = self.players[id].tutorial;
        if com == -1 {
            return;
        }
        if let Some(script) = self.scripts.find(trigger::IF_CLOSE, com, -1).cloned() {
            self.play_new(id, &script, None, &[], false);
        }
        self.players[id].tutorial = -1;
        self.players[id].send_shorts(out::TUT_OPEN, &[-1]);
    }

    /// Lets the engine's own scripts wait for their turn.
    pub fn enqueue_engine(&mut self, id: PlayerId, script: Arc<Script>) {
        self.players[id].engine_queue.push(Queued { kind: Kind::Normal, script, args: Vec::new(), delay: 0 });
    }

    pub fn change_stat(&mut self, id: PlayerId, stat: i32) {
        if let Some(script) = self.scripts.find(trigger::CHANGESTAT, stat, -1).cloned() {
            self.enqueue_engine(id, script);
        }
    }

    pub fn add_xp(&mut self, id: PlayerId, stat: usize, xp: i32, multiply: bool) {
        if xp == 0 {
            return;
        }
        let gain = xp as i64 * if multiply { self.config.xp_rate as i64 } else { 1 };
        let p = &mut self.players[id];
        p.data.xp[stat] = (p.data.xp[stat] as i64 + gain).min(stats::MAX_XP as i64) as i32;
        let before = p.data.base[stat];
        let level = stats::level_of(p.data.xp[stat]);
        if p.data.levels[stat] == before {
            p.data.levels[stat] = level;
        }
        p.data.base[stat] = level;
        if level > before {
            if p.data.levels[stat] < before {
                p.data.levels[stat] += level - before;
            }
            let total = |counts: fn(usize) -> bool| (0..stats::COUNT).filter(|&s| counts(s)).map(|s| self.players[id].data.base[s] as i32).sum::<i32>();
            let (all, free) = (total(|s| !matches!(s, 18 | 19)), total(|s| !matches!(s, 9 | 15..=19)));
            self.change_stat(id, stat as i32);
            self.log(id, crate::orders::ADVENTURE, format!("Levelled up {} from {before} to {level}", stats::NAMES[stat]));
            if all / 250 > (all - (level - before) as i32) / 250 {
                self.log(id, crate::orders::ADVENTURE, format!("Reached total level {}", all / 250 * 250));
            }
            if all == 1881 {
                self.log(id, crate::orders::ADVENTURE, "Reached total level 1881 - you beat p2p!".into());
            }
            if free == 1485 {
                self.log(id, crate::orders::ADVENTURE, "Reached total level 1485 - you beat f2p!".into());
            }
            if let Some(script) = self.scripts.find_exact(trigger::ADVANCESTAT, stat as i32, -1).cloned() {
                self.enqueue_engine(id, script);
            }
        }
        self.players[id].update_combat();
    }

    // Npcs

    /// Gives an npc a place in the world. Without a free number it does not get one.
    pub fn add_npc(&mut self, mut npc: Npc, ticks: i32) -> Option<NpcId> {
        let free = |nid: &usize| self.nids[*nid].is_none();
        let nid = (self.last_nid + 1..NIDS - 1).find(free).or_else(|| (0..NIDS - 1).find(free))?;
        self.last_nid = nid;
        npc.index = nid as i32;
        let id = self.npcs.add(npc);
        self.nids[nid] = Some(id);
        self.npc_count += 1;
        self.enter_npc(id, ticks);
        Some(id)
    }

    /// Puts it where it starts.
    pub fn enter_npc(&mut self, id: NpcId, ticks: i32) {
        let npc = &mut self.npcs[id];
        (npc.at.x, npc.at.z) = (npc.start.x, npc.start.z);
        npc.active = true;
        self.ground.enter_npc(npc.at, npc.index);
        npc.presence(&mut self.ground, npc.at, true);
        npc.respawn(&self.types);
        npc.play_anim(&self.types.seqs, -1, 0);
        if ticks > -1 {
            npc.life = ticks.max(1);
        }
        let (kind, category) = (npc.kind, npc.config(&self.types).category);
        if let Some(script) = self.scripts.find(trigger::AI_SPAWN, kind, category) {
            self.npc_events.push((id, script.clone()));
        }
    }

    /// Takes it out of the world: until it respawns, or for good.
    pub fn remove_npc(&mut self, id: NpcId, ticks: i32) {
        let ticks = if ticks > -1 { self.ground.scale(ticks).max(1) } else { -1 };
        let npc = &mut self.npcs[id];
        if !npc.active {
            return;
        }
        npc.active = false;
        self.ground.leave_npc(npc.at, npc.index);
        npc.presence(&mut self.ground, npc.at, false);
        if npc.fixed {
            if ticks > -1 {
                npc.life = ticks;
            }
            return;
        }
        self.nids[npc.index as usize] = None;
        self.npc_count -= 1;
        npc.index = -1;
        npc.script = None;
        npc.script_id = 0;
        npc.delayed = false;
        npc.delayed_until = -1;
        npc.hunt_target = None;
        npc.queue.clear();
        self.gone.push_back((self.tick, Target::Npc(id)));
    }

    pub fn despawned(&mut self, id: NpcId) {
        let npc = &self.npcs[id];
        if let Some(script) = self.scripts.find(trigger::AI_DESPAWN, npc.kind, npc.config(&self.types).category) {
            self.npc_events.push((id, script.clone()));
        }
    }

    pub fn drop_later(&mut self, at: Coord, obj: i32, count: i32, receiver: i64, ticks: i32, delay: i32) {
        self.late_objs.push(Delayed { at, obj, count, receiver, ticks, delay });
    }

    // Logging in and out

    /// Somebody the login server let in. They join at the end of the tick.
    pub fn join(&mut self, player: Player) {
        let id = self.players.add(player);
        self.new_players.push(id);
    }

    /// Whether the save of a player who left is still on its way.
    pub fn is_leaving(&self, name: &str) -> bool {
        self.leaving.contains_key(name)
    }
    pub fn left(&mut self, name: &str, saved: bool) {
        if saved {
            self.leaving.remove(name);
        } else if self.is_leaving(name) {
            eprintln!("Could not save {name}, trying again in 15 seconds");
        }
    }
    pub fn forget_leaving(&mut self) {
        self.leaving.clear();
    }

    pub fn remove_player(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        let slot = p.index;
        if slot == -1 {
            return;
        }
        p.disconnect();
        let at = p.at;
        self.ground.leave_player(at, slot);
        self.ground.slots.remove(&p.hash);
        self.slots[slot as usize] = None;
        self.turns.retain(|_, p| *p != id);
        use crate::route::{Area, flag};
        self.ground.collision.change_area(Area::tile(at.x, at.z), at.level, flag::NPC_OCC | flag::PLAYER_OCC, false);
        for nid in std::mem::take(&mut p.around.npcs) {
            if let Some(npc) = self.nids[nid as usize] {
                self.npcs[npc].observers -= 1;
            }
        }
        p.around = Default::default();
        p.index = -1;
        p.uid = -1;
        p.script = None;
        p.script_id = 0;
        p.resume_buttons.clear();
        p.shown.clear();
        p.queue.clear();
        p.weak_queue.clear();
        p.engine_queue.clear();
        p.cameras.clear();
        p.timers.clear();
        p.heroes.clear();
        p.active = false;
        let (name, save) = (p.name.clone(), Arc::from(p.save(&self.types)));
        self.flush_tracking(id);
        self.log(id, crate::orders::MODERATOR, "Logged out".into());
        self.leaving.insert(name.clone(), Leaving { save, tried: None });
        self.orders.push(Order::FriendLogout { name });
        self.gone.push_back((self.tick, Target::Player(id)));
    }

    // The tick

    pub fn cycle(&mut self) {
        let start = Instant::now();
        self.stats = Stats::default();
        type Phase = (&'static str, fn(&mut World));
        let phases: [Phase; 11] = [
            ("world", World::process_world),
            ("client in", World::process_clients_in),
            ("npc events", World::process_npc_events),
            ("npcs", World::process_npcs),
            ("players", World::process_players),
            ("logouts", World::process_logouts),
            ("logins", World::process_logins),
            ("zones", |w| w.ground.turn()),
            ("info", World::process_info),
            ("client out", World::process_clients_out),
            ("cleanup", World::process_cleanup),
        ];
        for (name, phase) in phases {
            let start = Instant::now();
            phase(self);
            self.stats.parts.push((name, start.elapsed()));
        }
        if self.is_shutdown() {
            self.process_shutdown();
        }
        if self.tick > 0 && self.tick % SAVE_RATE == 0 {
            for id in self.everybody() {
                let p = &mut self.players[id];
                let order = Order::Autosave { name: p.name.clone(), save: Arc::from(p.save(&self.types)) };
                self.orders.push(order);
            }
        }
        if self.tick > 0 && self.tick % CHECK_IN_RATE == 0 {
            for id in self.everybody() {
                self.log(id, crate::orders::MODERATOR, "Server check in".into());
            }
        }
        let wealth = std::mem::take(&mut self.wealth);
        self.orders.extend(wealth.into_iter().map(Order::Wealth));
        self.tick += 1;
        self.ground.tick = self.tick;
        self.stats.total = start.elapsed();
    }

    /// Keeps a mistake in what happens to one player or npc from ending the world for everybody.
    fn guard(&mut self, what: impl FnOnce(&Self) -> String, act: impl FnOnce(&mut Self)) -> bool {
        let done = catch_unwind(AssertUnwindSafe(|| act(self))).is_ok();
        if !done {
            eprintln!("Failed to process {}", what(self));
        }
        done
    }

    fn for_each_player(&mut self, act: fn(&mut World, PlayerId)) {
        for id in self.everybody() {
            if self.players[id].index != -1 && !self.guard(|w| w.players[id].name.clone(), |w| act(w, id)) {
                self.players[id].disconnect();
            }
        }
    }

    fn process_world(&mut self) {
        let mut at = self.queue.first();
        while let Some(id) = at {
            if self.queue.get(id).is_some_and(|w| self.tick >= w.tick)
                && let Some(waiting) = self.queue.take(id)
            {
                let mut run = waiting.script;
                match self.execute(&mut run) {
                    Status::Suspended | Status::NpcSuspended | Status::WorldSuspended => self.suspend(run, None),
                    _ => {}
                }
            }
            at = self.queue.following();
        }
        let mut at = self.late_objs.first();
        while let Some(id) = at {
            if self.late_objs.get(id).is_some_and(|o| {
                o.delay -= 1;
                o.delay < 0
            }) && let Some(o) = self.late_objs.take(id)
            {
                self.ground.add_obj(o.at, o.obj, o.count, o.receiver, o.ticks);
            }
            at = self.late_objs.following();
        }
        if self.player_count() == 0 {
            return;
        }
        for nid in 0..self.nids.len() {
            let Some(id) = self.nids[nid] else { continue };
            let npc = &self.npcs[id];
            if npc.active && npc.observers > 0 && self.types.hunts.get(npc.hunt_mode).is_some_and(|h| h.prey == Prey::Player) {
                self.hunt(id);
            }
        }
    }

    fn process_clients_in(&mut self) {
        self.for_each_player(|w, id| {
            let afk_roll = w.tick % AFK_RATE == 0;
            let p = &mut w.players[id];
            p.data.playtime = p.data.playtime.wrapping_add(1);
            if afk_roll {
                p.afk_event = fastrand::f64() < if p.is_afk() { 1.0 / 12.0 } else { 1.0 / 24.0 };
            }
            if p.tracking.data.data.len() >= 1500 {
                w.flush_tracking(id);
            }
            if w.read_client(id) {
                let p = &mut w.players[id];
                if p.user_path || p.op_called {
                    if p.delayed {
                        p.unset_map_flag();
                        return;
                    }
                    p.move_click = p.busy() || !p.op_called;
                }
            }
            if let Some(text) = w.players[id].chat_log.take() {
                let p = &w.players[id];
                w.orders.push(Order::PublicChat { session: p.session.clone(), coord: p.at.pack(), text });
            }
        });
    }

    fn process_npc_events(&mut self) {
        let mut at = self.npc_events.first();
        while let Some(event) = at {
            let ready = self.npc_events.get(event).is_some_and(|e| self.npcs.get(e.0).is_none_or(|n| !n.delayed));
            if ready && let Some((id, script)) = self.npc_events.take(event)
                && self.npcs.get(id).is_some()
            {
                let run = self.prepare(&script, Some(Target::Npc(id)), None, &[]);
                self.play_npc(id, run);
            }
            at = self.npc_events.following();
        }
    }

    fn process_npcs(&mut self) {
        for nid in 0..self.nids.len() {
            let Some(id) = self.nids[nid] else { continue };
            let name = |w: &World| format!("npc {} (nid {nid})", w.types.npcs.name(w.npcs[id].kind));
            if !self.guard(name, |w| w.npc_turn(id)) {
                self.remove_npc(id, 0);
            }
        }
    }

    fn process_players(&mut self) {
        self.for_each_player(World::player_turn);
    }

    fn process_logouts(&mut self) {
        for id in self.everybody() {
            let (shutdown, tick) = (self.is_shutdown(), self.tick);
            let p = &mut self.players[id];
            let mut force = false;
            if shutdown || tick - p.last_response >= NO_RESPONSE {
                p.logging_out = true;
                force = true;
            } else if tick - p.last_connected >= NO_CONNECTION {
                p.request_idle_logout = true;
            }
            if p.request_logout || p.request_idle_logout {
                if tick >= p.prevent_logout_until {
                    p.logging_out = true;
                } else if p.request_logout
                    && let Some(text) = p.prevent_logout.take()
                {
                    p.message(&text);
                }
                p.request_logout = false;
                p.request_idle_logout = false;
            }
            if !p.logging_out || !force && tick < p.prevent_logout_until {
                continue;
            }
            self.close_modal(id, true);
            let p = &self.players[id];
            let discardable = p.queue.iter().all(|q| q.kind == Kind::Long && q.args.first() == Some(&Val::Int(1)));
            if !discardable || !p.engine_queue.is_empty() || !self.can_access(id) {
                continue;
            }
            match self.scripts.find_exact(trigger::LOGOUT, -1, -1).cloned() {
                Some(script) => {
                    let mut run = self.prepare(&script, Some(Target::Player(id)), None, &[]);
                    run.context.pointers |= pointer::PROTECTED;
                    self.execute(&mut run);
                    self.remove_player(id);
                }
                None => {
                    eprintln!("There is no script for [logout,_]");
                    self.remove_player(id);
                }
            }
        }
        for (name, leaving) in &mut self.leaving {
            if leaving.tried.is_none_or(|t| t.elapsed() >= RETRY_SAVE) {
                leaving.tried = Some(Instant::now());
                self.orders.push(Order::Logout { name: name.clone(), save: leaving.save.clone() });
            }
        }
    }

    /// Turns somebody away who was already let in.
    fn turn_away(&mut self, id: PlayerId, answer: u8, forget: bool) {
        if let Some(mut p) = self.players.remove(id) {
            if forget {
                self.orders.push(Order::ForceLogout { name: p.name.clone() });
            }
            if let Some(socket) = &mut p.socket {
                socket.raw(&[answer]);
                socket.close();
            }
        }
    }

    fn process_logins(&mut self) {
        for id in std::mem::take(&mut self.new_players) {
            let (name, hash, reconnecting) = (self.players[id].name.clone(), self.players[id].hash, self.players[id].reconnecting);
            if self.is_leaving(&name) {
                self.log(id, crate::orders::ENGINE, "Tried to log in - old session is mid-logout".into());
                self.turn_away(id, 5, false);
                continue;
            }
            if let Some(other) = self.player_by_hash(hash) {
                if reconnecting {
                    self.take_over(other, id);
                } else {
                    self.log(id, crate::orders::ENGINE, "Tried to log in - already logged in".into());
                    self.turn_away(id, 5, false);
                }
                continue;
            }
            if self.shutdown_soon() {
                self.log(id, crate::orders::ENGINE, "Tried to log in - server is shutting down".into());
                self.turn_away(id, 14, true);
                continue;
            }
            let Some(slot) = (1..SLOTS).find(|&s| self.slots[s].is_none()) else {
                self.log(id, crate::orders::ENGINE, "Tried to log in - world full".into());
                self.turn_away(id, 7, true);
                continue;
            };
            self.log(id, crate::orders::MODERATOR, if reconnecting { "Logged in (client reports reconnecting)" } else { "Logged in" }.into());
            let p = &mut self.players[id];
            if let Some(socket) = &mut p.socket {
                // The last one lets the client send how the mouse moves.
                socket.raw(&[2, p.staff.clamp(0, 2) as u8, 1]);
            }
            let bucket = p.socket.as_ref().map_or(1, |s| bucket(&s.address));
            self.serial += 1;
            self.turns.insert((bucket, self.serial), id);
            self.slots[slot] = Some(id);
            self.ground.slots.insert(hash, slot as i32);
            p.index = slot as i32;
            p.uid = ((p.hash & 0x1f_ffff) << 11 | slot as i64) as i32;
            p.tele = true;
            p.move_click = false;
            self.ground.enter_player(p.at, slot as i32);
            self.greet(id);
            if let Some(tick) = self.shutdown_tick {
                self.players[id].send_shorts(out::UPDATE_REBOOT_TIMER, &[tick - self.tick]);
            }
            self.tell_friends(id);
        }
    }

    pub fn tell_friends(&mut self, id: PlayerId) {
        let p = &self.players[id];
        self.orders.push(Order::FriendLogin { name: p.name.clone(), private: p.data.chat.private, staff: p.staff });
    }

    /// Everything that a client needs to know at first.
    fn greet(&mut self, id: PlayerId) {
        let friends = self.config.friend;
        self.rebuild_normal(id, false);
        let p = &mut self.players[id];
        let chat = p.data.chat;
        p.send(out::CHAT_FILTER_SETTINGS, |w| [chat.public, chat.private, chat.trade].into_iter().for_each(|v| w.p1(v)));
        p.send(out::FRIENDLIST_LOADED, |w| w.p1(if friends { 1 } else { 2 }));
        if !friends {
            p.send(out::UPDATE_IGNORELIST, |_| {});
        }
        p.send(out::IF_CLOSE, |_| {});
        let (slot, members) = (p.index, p.members);
        p.send(out::UPDATE_PID, |w| {
            w.p2(slot);
            w.p1(members as i32);
        });
        p.send_all_vars(&self.types);
        p.send(out::RESET_ANIMS, |_| {});
        if let Some(script) = self.scripts.find_exact(trigger::LOGIN, -1, -1).cloned() {
            self.play_new(id, &script, None, &[], true);
        }
        let p = &mut self.players[id];
        p.last_step = (p.at.x - 1, p.at.z);
        p.active = true;
    }

    /// Somebody lost their connection and is back while their character still stands around.
    fn take_over(&mut self, id: PlayerId, new: PlayerId) {
        let Some(newcomer) = self.players.remove(new) else { return };
        let node = self.config.node;
        if let Some(mut old) = self.players[id].socket.take() {
            self.orders.push(Order::Session {
                session: newcomer.session.clone(),
                coord: newcomer.at.pack(),
                kind: crate::orders::MODERATOR,
                text: format!("Logged to world {node} replacing session {}", old.session),
            });
            old.close();
        }
        for nid in std::mem::take(&mut self.players[id].around.npcs) {
            if let Some(npc) = self.nids[nid as usize] {
                self.npcs[npc].observers -= 1;
            }
        }
        let left = self.shutdown_tick.map(|t| t - self.tick);
        let p = &mut self.players[id];
        p.around = Default::default();
        p.session = newcomer.session.clone();
        p.socket = newcomer.socket;
        p.low_memory = newcomer.low_memory;
        p.last_connected = self.tick;
        p.last_response = self.tick;
        if let Some(socket) = &mut p.socket {
            socket.raw(&[15]);
        }
        p.send_all_vars(&self.types);
        self.rebuild_normal(id, true);
        if let Some(left) = left {
            self.players[id].send_shorts(out::UPDATE_REBOOT_TIMER, &[left]);
        }
        self.close_modal(id, true);
        let p = &mut self.players[id];
        for (tab, com) in p.tabs.into_iter().enumerate() {
            p.set_tab(com, tab as i32);
        }
        p.shown.iter_mut().for_each(|s| s.fresh = true);
        (0..stats::COUNT).for_each(|stat| p.send_stat(stat));
        p.send_energy();
        p.send(out::RESET_ANIMS, |_| {});
        p.masks |= crate::walker::player_mask::FACE_ENTITY | crate::walker::player_mask::APPEARANCE;
        p.speed = Speed::Instant;
        p.tele = true;
        p.jump = true;
        self.tell_friends(id);
    }

    fn process_info(&mut self) {
        for id in self.everybody() {
            self.rebuild_normal(id, false);
            let p = &self.players[id];
            if p.masks & crate::walker::player_mask::APPEARANCE != 0 || p.appearance.is_empty() {
                let inv = p.appearance_inv;
                let worn = self.inv(id, inv).cloned();
                self.players[id].pack_appearance(&self.types, worn.as_ref(), self.tick);
            }
        }
    }

    fn process_clients_out(&mut self) {
        let crowd = crate::info::Crowd::new(self);
        for id in self.everybody() {
            if self.players[id].socket.is_none() {
                continue;
            }
            let done = self.guard(|w| w.players[id].name.clone(), |w| {
                w.update_map(id);
                w.update_info(id, &crowd);
                w.update_zones(id);
                w.update_invs(id);
                let p = &mut w.players[id];
                p.send_stats();
                p.update_afk_zones();
                p.send_modals();
            });
            let p = &mut self.players[id];
            if !done {
                p.disconnect();
            } else if let Some(socket) = &mut p.socket {
                socket.flush();
                self.stats.bytes_in += std::mem::take(&mut socket.bytes_in);
                self.stats.bytes_out += std::mem::take(&mut socket.bytes_out);
            }
        }
    }

    fn process_cleanup(&mut self) {
        self.ground.clean_up();
        for id in self.everybody() {
            let p = &mut self.players[id];
            let speed = if p.run { Speed::Run } else { Speed::Walk };
            p.end_tick(speed);
            p.protect = false;
            p.chat = None;
            p.chat_log = None;
            p.social_protect = false;
            p.report_protect = false;
            p.data.invs.iter_mut().for_each(|i| i.changed.clear());
            let face = self.face_of(self.players[id].target);
            self.players[id].set_face_entity(face);
        }
        for nid in 0..self.nids.len() {
            let Some(id) = self.nids[nid] else { continue };
            self.npcs[id].end_tick(Speed::Walk);
            let face = self.face_of(self.npcs[id].target);
            self.npcs[id].set_face_entity(face);
        }
        for inv in &mut self.invs {
            inv.changed.clear();
            restock(&self.types, inv, self.tick);
        }
        while let Some(&(when, who)) = self.gone.front()
            && self.tick - when > REMEMBER
        {
            self.gone.pop_front();
            match who {
                Target::Player(id) => drop(self.players.remove(id)),
                Target::Npc(id) => drop(self.npcs.remove(id)),
                _ => {}
            }
        }
    }

    /// How the protocol calls somebody that others look at.
    pub fn face_of(&self, target: Option<Target>) -> i32 {
        match target {
            Some(Target::Player(id)) => self.players[id].index + 32768,
            Some(Target::Npc(id)) => self.npcs[id].index,
            _ => -1,
        }
    }

    fn process_shutdown(&mut self) {
        for id in self.everybody() {
            self.players[id].disconnect();
        }
        if self.shutdown_tick.is_some_and(|t| self.tick - t >= 1024) {
            for id in self.everybody() {
                eprintln!("{} did not leave and is removed", self.players[id].name);
                self.log(id, crate::orders::ENGINE, "Player force removed!".into());
                self.remove_player(id);
            }
        }
        self.finished = self.player_count() == 0 && self.leaving.is_empty();
    }

    /// Saves everybody as they are, for when the world cannot go on.
    pub fn save_everybody(&mut self) {
        for id in self.everybody() {
            let _ = catch_unwind(AssertUnwindSafe(|| self.remove_player(id)));
        }
        for (name, leaving) in &mut self.leaving {
            self.orders.push(Order::Logout { name: name.clone(), save: leaving.save.clone() });
        }
    }

    /// Everybody whose save has yet to be confirmed.
    pub fn saves_left(&self) -> usize {
        self.leaving.len()
    }

    /// Gives up on having those saves confirmed.
    pub fn rescue_saves(&mut self) {
        self.orders.extend(std::mem::take(&mut self.leaving).into_iter().map(|(name, leaving)| Order::Rescue { name, save: leaving.save }));
    }

    /// Replaces what the configs and scripts say, after the content was built again.
    pub fn reload(&mut self, types: Arc<Types>, scripts: Arc<Scripts>, clear_shops: bool) {
        self.scripts = scripts;
        if self.vars.len() != types.varss.len() as usize {
            let old = std::mem::take(&mut self.vars);
            self.vars = types.varss.iter().map(|(_, v)| if matches!(v.kind, kind::INT | kind::STRING) { 0 } else { -1 }).collect();
            self.vars.iter_mut().zip(old).for_each(|(new, old)| *new = old);
        }
        for player in self.everybody() {
            let vars = &mut self.players[player].data.vars;
            vars.resize(types.varps.len() as usize, 0);
        }
        if clear_shops {
            self.invs = types.invs.iter().filter(|(_, t)| t.scope == Scope::Shared).map(|(id, _)| Inventory::new(&types, id)).collect();
            let kept: HashSet<i32> = types.invs.iter().filter(|(_, t)| t.scope != Scope::Temp).map(|(id, _)| id).collect();
            for player in self.everybody() {
                self.players[player].data.invs.retain(|i| kept.contains(&i.kind));
            }
        }
        self.ground.set_types(types.clone());
        self.types = types;
    }
}

/// Which of the eight lists that take turns somebody is in. It depends on where they come from.
fn bucket(address: &str) -> u8 {
    match address.parse() {
        Ok(std::net::IpAddr::V4(ip)) => ip.octets()[3] & 7,
        Ok(std::net::IpAddr::V6(ip)) => ip.octets()[15] & 7,
        Err(_) => 1,
    }
}

/// Lets a shop slowly go back to what it usually has.
fn restock(types: &Types, inv: &mut Inventory, tick: i32) {
    let t = types.invs.at(inv.kind);
    if !t.restock || t.stock.is_empty() {
        return;
    }
    for slot in 0..inv.size() {
        let Some(item) = inv.get(slot) else { continue };
        let stock = t.stock.get(slot);
        let due = |rate: i32| rate != 0 && tick % rate == 0;
        match stock {
            Some(s) if item.count < s.count && due(s.rate) => inv.set(slot, Some(crate::inventory::Item { count: item.count + 1, ..item })),
            Some(s) if item.count > s.count && due(s.rate) => drop(inv.remove(types, item.obj, 1, slot)),
            _ if t.allstock && stock.is_none_or(|s| s.count == 0) && due(STOCK_RATE) => drop(inv.remove(types, item.obj, 1, slot)),
            _ => {}
        }
    }
}
