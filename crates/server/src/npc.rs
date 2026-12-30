//! A creature: everything about it that does not need the rest of the world.

use crate::{
    coord::Coord,
    player::Heroes,
    queue::Queue,
    route::{Terrain, flag},
    types::{BlockWalk, MoveRestrict, NpcType, Types, kind},
    walker::{Legs, Pathing, Target, Walker, npc_mask as mask},
    world::Run,
};
use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
};

/// What a creature is up to. Scripts call these `npc_modes`. Options 1 to 5 follow each other.
pub mod mode {
    pub const NULL: i32 = -1;
    pub const NONE: i32 = 0;
    pub const WANDER: i32 = 1;
    pub const PATROL: i32 = 2;
    pub const ESCAPE: i32 = 3;
    pub const FOLLOW: i32 = 4;
    pub const FACE: i32 = 5;
    pub const FACE_CLOSE: i32 = 6;
    pub const OPPLAYER1: i32 = 7;
    pub const APPLAYER1: i32 = 12;
    pub const OPLOC1: i32 = 17;
    pub const APLOC1: i32 = 22;
    pub const OPOBJ1: i32 = 27;
    pub const APOBJ1: i32 = 32;
    pub const OPNPC1: i32 = 37;
    pub const APNPC1: i32 = 42;
    pub const APNPC5: i32 = 46;
    pub const QUEUE1: i32 = 47;
    pub const QUEUE20: i32 = 66;
}

/// Whether a mode is one that needs to be next to its target (`Some(true)`), or only near it.
pub fn is_op(mode: i32) -> Option<bool> {
    (mode::OPPLAYER1..=mode::APNPC5).contains(&mode).then_some((mode - mode::OPPLAYER1) / 5 % 2 == 0)
}

/// What a creature did when it wanted something from its target.
pub fn trigger_of(mode: i32) -> Option<i32> {
    use crate::trigger::*;
    if (mode::QUEUE1..=mode::QUEUE20).contains(&mode) {
        return Some(AI_QUEUE1 + mode - mode::QUEUE1);
    }
    let at = (mode::OPPLAYER1..=mode::APNPC5).contains(&mode).then_some(mode - mode::OPPLAYER1)?;
    let first = [AI_OPPLAYER1, AI_APPLAYER1, AI_OPLOC1, AI_APLOC1, AI_OPOBJ1, AI_APOBJ1, AI_OPNPC1, AI_APNPC1][at as usize / 5];
    Some(first + at % 5)
}

pub struct Queued {
    pub trigger: i32,
    pub arg: i32,
    pub delay: i32,
}

pub struct Npc {
    walker: Walker,
    pub base_kind: i32,
    pub kind: i32,
    pub start: Coord,
    /// Comes back after it died, where others are gone for good.
    pub fixed: bool,
    /// Ticks until it comes back, turns back or goes.
    pub life: i32,
    pub levels: [i32; 6],
    pub base: [i32; 6],
    pub vars: Vec<i32>,
    pub var_texts: HashMap<i32, String>,
    pub script: Option<Box<Run>>,
    pub script_id: u64,
    pub queue: Queue<Queued>,
    pub timer_interval: i32,
    pub timer_clock: i32,
    pub regen_interval: i32,
    pub regen_clock: i32,
    pub hunt_clock: i32,
    pub hunt_mode: i32,
    pub hunt_range: i32,
    pub hunt_target: Option<Target>,
    pub next_patrol: usize,
    pub patrol_delay: i32,
    pub reset_on_revert: bool,
    pub stuck: i32,
    pub heroes: Heroes,
    /// How many clients know of it.
    pub observers: i32,
}

impl Deref for Npc {
    type Target = Walker;
    fn deref(&self) -> &Walker {
        &self.walker
    }
}
impl DerefMut for Npc {
    fn deref_mut(&mut self) -> &mut Walker {
        &mut self.walker
    }
}

impl Npc {
    pub fn new(types: &Types, at: Coord, kind: i32, fixed: bool) -> Self {
        let t = types.npcs.at(kind);
        let mut walker = Walker::new(true, at, t.size, t.blockwalk, Pathing::Naive);
        walker.op = t.defaultmode;
        Npc {
            walker,
            base_kind: kind,
            kind,
            start: at,
            fixed,
            life: -1,
            levels: t.stats,
            base: t.stats,
            vars: blank_vars(types),
            var_texts: HashMap::new(),
            script: None,
            script_id: 0,
            queue: Queue::default(),
            timer_interval: t.timer.max(0),
            timer_clock: 0,
            regen_interval: 0,
            regen_clock: 0,
            hunt_clock: 0,
            hunt_mode: t.huntmode,
            hunt_range: t.huntrange,
            hunt_target: None,
            next_patrol: 0,
            patrol_delay: -1,
            reset_on_revert: true,
            stuck: 0,
            heroes: Heroes::default(),
            observers: 0,
        }
    }

    pub fn nid(&self) -> i32 {
        self.walker.index
    }
    pub fn uid(&self) -> i32 {
        if self.nid() == -1 { -1 } else { self.kind << 16 | self.nid() }
    }
    pub fn config<'a>(&self, types: &'a Types) -> &'a NpcType {
        types.npcs.at(self.kind)
    }
    pub fn is_valid(&self) -> bool {
        self.active && !self.delayed
    }

    /// What it may walk on and what blocks it.
    pub fn legs(&self, types: &Types) -> Legs {
        let restrict = self.config(types).moverestrict;
        let terrain = match restrict {
            MoveRestrict::NoMove => return None,
            MoveRestrict::Blocked => return Some((Terrain::Blocked, flag::OPEN)),
            MoveRestrict::BlockedNormal => Terrain::Sight,
            MoveRestrict::Indoors => Terrain::Indoors,
            MoveRestrict::Outdoors => Terrain::Outdoors,
            MoveRestrict::Normal | MoveRestrict::PassThru => Terrain::Normal,
        };
        let npcs = if self.block == BlockWalk::None { flag::OPEN } else { flag::NPC_OCC };
        let players = if restrict == MoveRestrict::PassThru { flag::OPEN } else { flag::PLAYER_OCC };
        Some((terrain, flag::BLOCK_NPC_AND_PLAYERS | npcs | players))
    }

    pub fn reset_defaults(&mut self, types: &Types) {
        self.forget_target();
        let t = self.config(types);
        self.op = t.defaultmode;
        self.hunt_mode = t.huntmode;
        self.hunt_range = t.huntrange;
        self.hunt_clock = 0;
        self.hunt_target = None;
        self.timer_interval = t.timer;
    }

    /// Starts over, as after its death.
    pub fn respawn(&mut self, types: &Types) {
        self.kind = self.base_kind;
        self.unfocus();
        self.play_anim(&types.seqs, -1, 0);
        let t = self.config(types);
        (self.levels, self.base) = (t.stats, t.stats);
        self.heroes.clear();
        self.queue.clear();
        self.script = None;
        self.script_id = 0;
        self.delayed = false;
        self.delayed_until = -1;
        self.path.clear();
        self.vars = blank_vars(types);
        self.var_texts.clear();
        self.reset_defaults(types);
        self.tele = true;
    }

    pub fn change_kind(&mut self, types: &Types, kind: i32, ticks: i32, reset: bool) {
        if !self.active || ticks < 1 {
            return;
        }
        self.kind = kind;
        self.masks |= mask::CHANGE_TYPE;
        self.reset_on_revert = reset;
        if reset {
            let stats = self.config(types).stats;
            for (i, level) in stats.into_iter().enumerate() {
                self.levels[i] = (level - (self.base[i] - self.levels[i])).max(0);
                self.base[i] = level;
            }
        }
        self.life = if kind == self.base_kind && self.fixed { -1 } else { ticks };
    }

    /// Goes one step towards its usual levels, once in a while.
    pub fn regenerate(&mut self, types: &Types) {
        self.regen_clock += 1;
        if self.regen_clock >= self.regen_interval {
            self.regen_interval = self.config(types).regenrate;
            self.regen_clock = 0;
            for (level, base) in self.levels.iter_mut().zip(self.base) {
                *level += (base - *level).signum();
            }
        }
    }

    pub fn hit(&mut self, damage: i32, kind: i32) {
        let damage = damage.min(self.levels[3]);
        self.levels[3] -= damage;
        self.show_hit(damage, kind);
    }

    pub fn wander(&mut self, range: i32) {
        let off = || (fastrand::f64() * f64::from(range * 2) - f64::from(range) + 0.5).floor() as i32;
        let (x, z) = (self.start.x + off(), self.start.z + off());
        if (x, z) != (self.at.x, self.at.z) {
            self.walk_to(x, z);
        }
    }
}

fn blank_vars(types: &Types) -> Vec<i32> {
    types.varns.iter().map(|(_, v)| if matches!(v.kind, kind::INT | kind::STRING) { 0 } else { -1 }).collect()
}
