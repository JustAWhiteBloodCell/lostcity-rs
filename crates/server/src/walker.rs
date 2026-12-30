//! What players and npcs have in common: they stand somewhere, walk, turn towards things, and look like
//! something to whoever is near.

use crate::{
    arena::Id,
    coord::{self, Coord, delta, fine},
    ground::{Ground, LocId, ObjId},
    npc::Npc,
    player::Player,
    route::{Area, Terrain, flag},
    types::{BlockWalk, SeqType, Table},
};

pub type PlayerId = Id<Player>;
pub type NpcId = Id<Npc>;

/// Anything that a script can be about, or that somebody can be after.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Player(PlayerId),
    Npc(NpcId),
    Loc(LocId),
    Obj(ObjId),
}

impl Target {
    /// Players and npcs, which can walk away.
    pub fn is_mobile(self) -> bool {
        matches!(self, Target::Player(_) | Target::Npc(_))
    }
}

/// Where a thing is and how much room it takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Spot {
    pub level: i32,
    pub area: Area,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speed {
    Stationary,
    Crawl,
    Walk,
    Run,
    /// Has just been put somewhere, so it does not walk in this tick.
    Instant,
}

/// How somebody finds their way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pathing {
    /// Straight ahead, until something is in the way.
    Naive,
    Smart,
    /// Through everything.
    Fly,
}

/// What somebody may walk on and what is in their way. Nothing at all means that they cannot walk.
pub type Legs = Option<(Terrain, u32)>;

/// What the update packets say about somebody. The bits differ between players and npcs.
pub mod player_mask {
    pub const APPEARANCE: u32 = 1;
    pub const ANIM: u32 = 2;
    pub const FACE_ENTITY: u32 = 4;
    pub const SAY: u32 = 8;
    pub const DAMAGE: u32 = 0x10;
    pub const FACE_COORD: u32 = 0x20;
    pub const CHAT: u32 = 0x40;
    /// The mask itself takes two bytes.
    pub const BIG: u32 = 0x80;
    pub const SPOT_ANIM: u32 = 0x100;
    pub const EXACT_MOVE: u32 = 0x200;
    pub const DAMAGE2: u32 = 0x400;
}
pub mod npc_mask {
    pub const DAMAGE2: u32 = 1;
    pub const ANIM: u32 = 2;
    pub const FACE_ENTITY: u32 = 4;
    pub const SAY: u32 = 8;
    pub const DAMAGE: u32 = 0x10;
    pub const CHANGE_TYPE: u32 = 0x20;
    pub const SPOT_ANIM: u32 = 0x40;
    pub const FACE_COORD: u32 = 0x80;
}

/// A forced movement, as over an agility obstacle. The times are in client ticks.
#[derive(Clone, Copy, Debug)]
pub struct ExactMove {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub start: i32,
    pub end: i32,
    pub facing: i32,
}

pub struct Walker {
    /// The slot of a player or the nid of an npc, or -1 once gone.
    pub index: i32,
    pub is_npc: bool,
    pub active: bool,
    pub at: Coord,
    pub size: i32,
    pub block: BlockWalk,
    pub pathing: Pathing,

    pub speed: Speed,
    pub walk_dir: i32,
    pub run_dir: i32,
    /// Where to walk. The next corner is the last one and the destination the first.
    pub path: Vec<(i32, i32)>,
    /// Where it was when the tick began.
    pub last_at: Option<Coord>,
    pub last_step: (i32, i32),
    /// Where followers should go.
    pub follow: (i32, i32),
    pub tele: bool,
    pub jump: bool,
    pub steps: i32,
    pub last_movement: i32,
    crawled: bool,

    pub walktrigger: i32,
    pub walktrigger_arg: i32,
    pub delayed: bool,
    pub delayed_until: i32,

    pub target: Option<Target>,
    /// For players the trigger of the approach, for npcs their mode.
    pub op: i32,
    /// What the target was when it was picked, and the component that is used on it.
    pub subject: (i32, i32),
    pub ap_range: i32,
    pub ap_range_called: bool,
    /// The middle of a loc or an obj that is still to be faced.
    pub face_later: Option<(i32, i32)>,

    pub masks: u32,
    /// What newcomers see it look at, in half tiles.
    pub facing: Option<(i32, i32)>,
    pub face_square: Option<(i32, i32)>,
    pub face_entity: i32,
    pub anim: i32,
    pub anim_delay: i32,
    pub say: Option<String>,
    /// Damage and its type, at most two at a time.
    pub hits: [(i32, i32); 2],
    hit_count: usize,
    pub spotanim: (i32, i32, i32),
    pub exact_move: Option<ExactMove>,
}

impl Walker {
    pub fn new(is_npc: bool, at: Coord, size: i32, block: BlockWalk, pathing: Pathing) -> Self {
        Walker {
            index: -1,
            is_npc,
            active: false,
            at,
            size,
            block,
            pathing,
            speed: Speed::Instant,
            walk_dir: -1,
            run_dir: -1,
            path: Vec::new(),
            last_at: None,
            last_step: (at.x - 1, at.z),
            follow: (-1, -1),
            tele: false,
            jump: false,
            steps: 0,
            last_movement: 0,
            crawled: false,
            walktrigger: -1,
            walktrigger_arg: 0,
            delayed: false,
            delayed_until: -1,
            target: None,
            op: -1,
            subject: (-1, -1),
            ap_range: 10,
            ap_range_called: false,
            face_later: None,
            masks: 0,
            facing: None,
            face_square: None,
            face_entity: -1,
            anim: -1,
            anim_delay: -1,
            say: None,
            hits: [(-1, -1); 2],
            hit_count: 0,
            spotanim: (-1, -1, -1),
            exact_move: None,
        }
    }

    pub fn area(&self) -> Area {
        Area::new(self.at.x, self.at.z, self.size, self.size)
    }
    pub fn spot(&self) -> Spot {
        Spot { level: self.at.level, area: self.area() }
    }
    fn mask(&mut self, player: u32, npc: u32) {
        self.masks |= if self.is_npc { npc } else { player };
    }

    // Walking

    pub fn has_path(&self) -> bool {
        !self.path.is_empty()
    }
    pub fn on_last_leg(&self) -> bool {
        self.path.len() <= 1
    }
    pub fn walk_to(&mut self, x: i32, z: i32) {
        self.path.clear();
        self.path.push((x, z));
    }
    /// Takes corners in the order that they are walked.
    pub fn follow_path(&mut self, corners: Vec<(i32, i32)>) {
        self.path = corners;
        self.path.reverse();
        self.path.truncate(25);
    }
    pub fn random_walk(&mut self) {
        let step = if fastrand::bool() { -1 } else { 1 };
        let (x, z) = (self.at.x, self.at.z);
        if fastrand::bool() { self.walk_to(x + step, z) } else { self.walk_to(x, z + step) }
    }

    /// Puts its presence in the world where it now is.
    fn move_presence(&self, ground: &mut Ground, from: Coord) {
        self.presence(ground, from, false);
        self.presence(ground, self.at, true);
        if from.zone() != self.at.zone() {
            if self.is_npc {
                ground.leave_npc(from, self.index);
                ground.enter_npc(self.at, self.index);
            } else {
                ground.leave_player(from, self.index);
                ground.enter_player(self.at, self.index);
            }
        }
    }

    /// Blocks the way of others, or stops doing so.
    pub fn presence(&self, ground: &mut Ground, at: Coord, add: bool) {
        let mask = match self.block {
            BlockWalk::None => return,
            BlockWalk::Npc => flag::NPC_OCC,
            BlockWalk::All => flag::NPC_OCC | flag::BLOCK_NPC_AND_PLAYERS,
            // Players also wipe out the mark of whatever npc they walked over.
            BlockWalk::Player if add => flag::PLAYER_OCC,
            BlockWalk::Player => flag::PLAYER_OCC | flag::NPC_OCC,
        };
        ground.collision.change_area(Area::new(at.x, at.z, self.size, self.size), at.level, mask, add);
    }

    /// Takes the steps of this tick. False if there was nowhere to go.
    pub fn walk(&mut self, ground: &mut Ground, legs: Legs) -> bool {
        if !self.has_path() || matches!(self.speed, Speed::Stationary | Speed::Instant) {
            return false;
        }
        if self.speed == Speed::Crawl {
            self.crawled = !self.crawled;
            if self.crawled && self.walk_dir == -1 {
                self.walk_dir = self.advance(ground, legs);
            }
        } else if self.walk_dir == -1 {
            self.walk_dir = self.advance(ground, legs);
            if self.speed == Speed::Run && self.walk_dir != -1 && self.run_dir == -1 {
                self.run_dir = self.advance(ground, legs);
            }
        }
        true
    }

    fn advance(&mut self, ground: &mut Ground, legs: Legs) -> i32 {
        let Some(legs) = legs else {
            self.path.clear();
            return -1;
        };
        let Some(&next) = self.path.last() else { return -1 };
        let from = self.at;
        let (dx, dz) = self.step(ground, next, legs);
        self.at.x += dx;
        self.at.z += dz;
        self.last_step = (from.x, from.z);
        self.move_presence(ground, from);
        if (self.at.x, self.at.z) == next {
            self.path.pop();
        }
        if from == self.at {
            return -1;
        }
        self.focus(fine(self.at.x + dx, self.size), fine(self.at.z + dz, self.size), false);
        self.steps += 1;
        coord::direction(from.x, from.z, self.at.x, self.at.z)
    }

    fn step(&self, ground: &Ground, next: (i32, i32), (terrain, extra): (Terrain, u32)) -> (i32, i32) {
        let (dx, dz) = delta(coord::direction(self.at.x, self.at.z, next.0, next.1));
        if self.pathing == Pathing::Fly {
            return (dx, dz);
        }
        let free = |dx: i32, dz: i32| ground.collision.can_travel(self.at.level, self.at.x, self.at.z, dx, dz, self.size, extra, terrain);
        if self.size == 1 && free(dx, dz) {
            (dx, dz)
        } else if dx != 0 && free(dx, 0) {
            (dx, 0)
        } else if dz != 0 && free(0, dz) {
            (0, dz)
        } else {
            (0, 0)
        }
    }

    /// Puts it somewhere else. False if that place does not exist, unless `anywhere` allows that.
    pub fn teleport(&mut self, ground: &mut Ground, to: Coord, anywhere: bool) -> bool {
        let to = Coord { level: to.level.clamp(0, 3), ..to };
        if !anywhere && !ground.collision.is_allocated(to.x, to.z, to.level) {
            return false;
        }
        let from = std::mem::replace(&mut self.at, to);
        let (dx, dz) = delta(coord::direction(from.x, from.z, to.x, to.z));
        self.focus(fine(to.x + dx, self.size), fine(to.z + dz, self.size), false);
        self.move_presence(ground, from);
        self.last_step = (to.x - 1, to.z);
        self.tele = true;
        if from.level != to.level {
            self.speed = Speed::Instant;
            self.jump = true;
        }
        true
    }

    /// Whoever got further than two tiles in a tick cannot have walked.
    pub fn check_distance(&mut self) {
        let last = self.last_at.unwrap_or_default();
        if self.area().distance(&Area::new(last.x, last.z, self.size, self.size)) > 2 {
            self.jump = true;
        }
    }

    // Turning

    /// Looks at a point given in half tiles. Newcomers always see that, others only if `tell` is set.
    pub fn focus(&mut self, x: i32, z: i32, tell: bool) {
        self.facing = Some((x, z));
        if tell {
            self.face_square = Some((x, z));
            self.mask(player_mask::FACE_COORD, npc_mask::FACE_COORD);
        }
    }
    pub fn face_tile(&mut self, x: i32, z: i32) {
        self.focus(fine(x, 1), fine(z, 1), true);
    }
    pub fn unfocus(&mut self) {
        self.facing = Some((fine(self.at.x, self.size), fine(self.at.z - 1, self.size)));
    }
    /// Turns to a loc or an obj once standing still.
    pub fn face_scenery(&mut self) {
        if self.target.is_some_and(Target::is_mobile) || self.steps != 0 {
            return;
        }
        if let Some((x, z)) = self.face_later.take() {
            self.focus(x, z, true);
        }
    }
    pub fn set_face_entity(&mut self, entity: i32) {
        if std::mem::replace(&mut self.face_entity, entity) != entity {
            self.masks |= player_mask::FACE_ENTITY;
        }
    }

    // Being after something

    pub fn forget_target(&mut self) {
        self.target = None;
        self.op = if self.is_npc { crate::npc::mode::NONE } else { -1 };
        self.subject = (-1, -1);
        self.ap_range = 10;
        self.ap_range_called = false;
    }

    // Looks

    pub fn play_anim(&mut self, seqs: &Table<SeqType>, anim: i32, delay: i32) {
        if anim >= seqs.len() {
            return;
        }
        let priority = |id: i32| seqs.get(id).map_or(0, |s| s.priority);
        if anim == -1 || self.anim == -1 || priority(anim) >= priority(self.anim) {
            (self.anim, self.anim_delay) = (anim, delay);
            self.masks |= player_mask::ANIM;
        }
    }
    pub fn play_spotanim(&mut self, id: i32, height: i32, delay: i32) {
        self.spotanim = (id, height, delay);
        self.mask(player_mask::SPOT_ANIM, npc_mask::SPOT_ANIM);
    }
    pub fn speak(&mut self, text: String) {
        self.say = Some(text);
        self.masks |= player_mask::SAY;
    }
    /// Shows a hit. The hitpoints themselves are the caller's.
    pub fn show_hit(&mut self, damage: i32, kind: i32) {
        self.hits[self.hit_count % 2] = (damage, kind);
        if self.hit_count % 2 == 1 {
            self.mask(player_mask::DAMAGE2, npc_mask::DAMAGE2);
        } else {
            self.masks |= player_mask::DAMAGE;
        }
        self.hit_count += 1;
    }

    /// Forgets what only mattered in this tick.
    pub fn end_tick(&mut self, speed: Speed) {
        self.speed = speed;
        self.walk_dir = -1;
        self.run_dir = -1;
        self.jump = false;
        self.tele = false;
        self.last_at = Some(self.at);
        self.steps = 0;
        self.ap_range_called = false;
        self.masks = 0;
        self.exact_move = None;
        (self.anim, self.anim_delay) = (-1, -1);
        self.say = None;
        self.hits = [(-1, -1); 2];
        self.hit_count = 0;
        self.spotanim = (-1, -1, -1);
        self.face_square = None;
    }
}
