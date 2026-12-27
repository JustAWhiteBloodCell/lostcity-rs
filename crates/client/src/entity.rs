use lc_cache::config::{Configs, MoveMode};
use lc_io::{Reader, text};
use std::sync::Arc;

/// A queued step in world tiles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Step {
    pub x: u16,
    pub z: u16,
    pub run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Npc(u16),
    Player(u16),
}

/// The animations an entity uses for standing, turning and walking; -1 for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anims {
    pub ready: i32,
    pub turn: i32,
    pub walk: i32,
    pub walk_back: i32,
    pub walk_left: i32,
    pub walk_right: i32,
    pub run: i32,
}

impl Default for Anims {
    fn default() -> Self {
        Anims { ready: -1, turn: -1, walk: -1, walk_back: -1, walk_left: -1, walk_right: -1, run: -1 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hit {
    pub damage: u8,
    pub kind: u8,
    /// Cycle at which the splat disappears.
    pub until: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub text: String,
    pub colour: u8,
    pub effect: u8,
    pub until: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spotanim {
    pub id: u16,
    pub height: i32,
    pub start: i64,
    /// -1 until it starts.
    pub frame: i32,
    pub cycle: i32,
}

/// A forced movement, such as an agility jump. Tiles are world coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactMove {
    pub from: (u16, u16),
    pub to: (u16, u16),
    /// Cycle at which it reaches `from`, and then `to`.
    pub reach_from: i64,
    pub reach_to: i64,
    pub facing: u8,
}

/// What players and NPCs have in common.
#[derive(Debug, Clone)]
pub struct Entity {
    /// Latest position first. The rest is only what a renderer still has to catch up with.
    pub route: [Step; 10],
    pub route_len: usize,
    pub size: i32,
    pub anims: Anims,
    pub turnspeed: i32,

    pub anim: i32,
    pub anim_frame: i32,
    pub anim_cycle: i32,
    pub anim_delay: i32,
    pub anim_loop: i32,
    /// Steps that were queued when the animation started.
    pub preanim_route_len: usize,
    /// Estimated end of the animation, for sessions that don't animate.
    pub(crate) anim_until: i64,

    pub facing: Option<Target>,
    /// A point to turn to, in half tiles; (0, 0) for none.
    pub face_square: (u16, u16),
    pub chat: Option<Box<Chat>>,
    pub hits: [Hit; 4],
    /// Cycle until which the health bar shows.
    pub combat_until: i64,
    pub health: u8,
    pub total_health: u8,
    pub spotanim: Option<Spotanim>,
    pub exact: Option<Box<ExactMove>>,

    /// Interpolated position in 1/128 tiles, and facing. Only kept up to date when animating.
    pub fine: (i32, i32),
    pub yaw: i32,
    pub dst_yaw: i32,
    pub move_anim: i32,
    pub move_anim_frame: i32,
    pub move_anim_cycle: i32,
    pub anim_delay_move: i32,
    pub needs_forward_padding: bool,
}

impl Default for Entity {
    fn default() -> Self {
        Entity {
            route: Default::default(),
            route_len: 0,
            size: 1,
            anims: Anims::default(),
            turnspeed: 32,
            anim: -1,
            anim_frame: 0,
            anim_cycle: 0,
            anim_delay: 0,
            anim_loop: 0,
            preanim_route_len: 0,
            anim_until: 0,
            facing: None,
            face_square: (0, 0),
            chat: None,
            hits: Default::default(),
            combat_until: 0,
            health: 0,
            total_health: 0,
            spotanim: None,
            exact: None,
            fine: (0, 0),
            yaw: 0,
            dst_yaw: 0,
            move_anim: -1,
            move_anim_frame: 0,
            move_anim_cycle: 0,
            anim_delay_move: 0,
            needs_forward_padding: false,
        }
    }
}

const STEPS: [(i32, i32); 8] = [(-1, 1), (0, 1), (1, 1), (-1, 0), (1, 0), (-1, -1), (0, -1), (1, -1)];

impl Entity {
    /// Position in world tiles (the south-west one for large entities).
    pub fn tile(&self) -> (i32, i32) {
        (self.route[0].x as i32, self.route[0].z as i32)
    }

    pub(crate) fn tile_centre(&self, (x, z): (u16, u16)) -> (i32, i32) {
        (x as i32 * 128 + self.size * 64, z as i32 * 128 + self.size * 64)
    }

    fn push_step(&mut self, step: Step) {
        self.route_len = (self.route_len + 1).min(9);
        self.route.copy_within(..self.route_len, 1);
        self.route[0] = step;
    }

    fn abort_anim_on_move(&mut self, config: &Configs) {
        if config.seqs.get(self.anim as usize).is_some_and(|s| s.postanim_move == MoveMode::DelayOrAbortAnim) {
            self.anim = -1;
        }
    }

    pub(crate) fn step(&mut self, run: bool, dir: i32, config: &Configs) {
        self.abort_anim_on_move(config);
        let (x, z) = self.tile();
        let (dx, dz) = STEPS[dir as usize & 7];
        self.push_step(Step { x: (x + dx) as u16, z: (z + dz) as u16, run });
    }

    pub(crate) fn teleport(&mut self, jump: bool, (x, z): (i32, i32), config: &Configs) {
        self.abort_anim_on_move(config);
        let (cx, cz) = self.tile();
        let step = Step { x: x as u16, z: z as u16, run: false };
        if !jump && (x - cx).abs() <= 8 && (z - cz).abs() <= 8 {
            self.push_step(step);
            return;
        }
        self.route[0] = step;
        self.abort_route();
        self.anim_delay_move = 0;
        self.fine = self.tile_centre((step.x, step.z));
    }

    pub(crate) fn abort_route(&mut self) {
        self.route_len = 0;
        self.preanim_route_len = 0;
    }

    /// Forgets the movement that nobody watched: it is where it was going.
    pub(crate) fn settle(&mut self, now: i64) {
        self.abort_route();
        self.exact = None;
        self.fine = self.tile_centre((self.route[0].x, self.route[0].z));
        self.yaw = self.dst_yaw;
        self.anim_delay_move = 0;
        if now >= self.anim_until {
            self.anim = -1;
        }
    }

    pub(crate) fn hit(&mut self, r: &mut Reader, now: i64) {
        let (damage, kind) = (r.g1() as u8, r.g1() as u8);
        if let Some(slot) = self.hits.iter_mut().find(|h| h.until <= now) {
            *slot = Hit { damage, kind, until: now + 70 };
        }
        self.combat_until = now + 300;
        self.health = r.g1() as u8;
        self.total_health = r.g1() as u8;
    }

    /// The animation that is playing, even in a session that doesn't animate.
    pub fn current_anim(&self, now: i64) -> Option<u16> {
        (self.anim != -1 && now < self.anim_until).then_some(self.anim as u16)
    }

    pub(crate) fn animate(&mut self, r: &mut Reader, now: i64, config: &Configs) {
        let id = r.g2_opt();
        let delay = r.g1();
        if self.anim != -1 && now >= self.anim_until {
            self.anim = -1;
        }
        if id == self.anim {
            self.anim_loop = 0;
        }
        let seqs = &config.seqs;
        let restart = if id == self.anim && id != -1 {
            seqs.get(id as usize).is_some_and(|s| s.duplicatebehaviour == 1)
        } else {
            let priority = |id: i32| seqs.get(id as usize).map_or(0, |s| s.priority);
            let replaces = id == -1 || self.anim == -1 || priority(id) >= priority(self.anim);
            if replaces {
                self.anim = id;
                self.preanim_route_len = self.route_len;
            }
            replaces
        };
        if restart {
            self.anim_frame = 0;
            self.anim_cycle = 0;
            self.anim_delay = delay;
            self.anim_loop = 0;
        }
        self.anim_until = match seqs.get(self.anim as usize) {
            Some(seq) => {
                let len: i64 = seq.frames.iter().map(|f| f.delay.max(1) as i64).sum();
                // A sequence without a loop point plays once.
                let plays = if seq.loops > 0 { seq.maxloops.max(1) as i64 } else { 1 };
                now + delay as i64 + len * plays
            }
            None => now,
        };
    }

    pub(crate) fn set_spotanim(&mut self, r: &mut Reader, now: i64) {
        let id = r.g2_opt();
        let info = r.g4();
        let start = now + (info & 0xffff) as i64;
        self.spotanim = (id != -1).then_some(Spotanim { id: id as u16, height: info >> 16, start, frame: if start > now { -1 } else { 0 }, cycle: 0 });
    }

    pub(crate) fn face_entity(&mut self, r: &mut Reader) {
        self.facing = match r.g2_opt() {
            -1 => None,
            npc @ ..0x8000 => Some(Target::Npc(npc as u16)),
            player => Some(Target::Player(player as u16 - 0x8000)),
        };
    }

    pub(crate) fn say(&mut self, text: String, colour: u8, effect: u8, until: i64) {
        self.chat = Some(Box::new(Chat { text, colour, effect, until }));
    }
}

#[derive(Debug, Clone, Default)]
pub struct Npc {
    pub index: u16,
    /// Index into the NPC configs.
    pub kind: u16,
    pub entity: Entity,
}

impl Npc {
    pub(crate) fn set_kind(&mut self, kind: i32, config: &Configs) -> bool {
        let Some(t) = config.npcs.get(kind as usize) else { return false };
        self.kind = kind as u16;
        self.entity.size = t.size;
        self.entity.turnspeed = t.turnspeed;
        // The original client really does swap left and right for NPCs.
        self.entity.anims = Anims {
            ready: t.readyanim,
            walk: t.walkanim,
            walk_back: t.walkanim_b,
            walk_left: t.walkanim_r,
            walk_right: t.walkanim_l,
            ..Anims::default()
        };
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appearance {
    pub name: String,
    pub gender: u8,
    pub headicons: u8,
    /// Per body slot: 0 for nothing, 256 + body part, or 512 + object.
    pub worn: [u16; 12],
    /// Set when the player looks like an NPC.
    pub transmog: Option<u16>,
    pub colours: [u8; 5],
    pub anims: Anims,
    pub combat_level: u8,
    pub skill_level: u16,
    pub team: u8,
}

/// How many choices there are for hair, torso, legs, feet and skin colour.
pub const COLOURS: [u8; 5] = [12, 16, 16, 6, 8];

impl Appearance {
    pub(crate) fn decode(data: &[u8], config: &Configs) -> Option<Self> {
        let mut r = Reader::new(data);
        let (gender, headicons) = (r.g1() as u8, r.g1() as u8);
        let (mut worn, mut transmog, mut team) = ([0; 12], None, 0);
        for (slot, worn) in worn.iter_mut().enumerate() {
            let high = r.g1();
            if high == 0 {
                continue;
            }
            let id = (high << 8) + r.g1();
            if slot == 0 && id == 0xffff {
                transmog = Some(r.g2() as u16);
                break;
            }
            *worn = id as u16;
            if let Some(t) = config.objs.get((id - 512) as usize).map(|o| o.team).filter(|&t| t != 0) {
                team = t;
            }
        }
        let colours = COLOURS.map(|count| Some(r.g1() as u8).filter(|&c| c < count).unwrap_or(0));
        let anims = Anims {
            ready: r.g2_opt(),
            turn: r.g2_opt(),
            walk: r.g2_opt(),
            walk_back: r.g2_opt(),
            walk_left: r.g2_opt(),
            walk_right: r.g2_opt(),
            run: r.g2_opt(),
        };
        let name = text::screen_name_of(r.g8());
        let (combat_level, skill_level) = (r.g1() as u8, r.g2() as u16);
        (!r.overrun()).then_some(Appearance { name, gender, headicons, worn, transmog, colours, anims, combat_level, skill_level, team })
    }
}

/// A loc drawn as part of a player for a while, such as an obstacle being climbed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Carried {
    pub loc: u16,
    pub shape: u8,
    pub angle: u8,
    /// World tile it stands on, and the tiles it covers.
    pub tile: (i32, i32),
    pub min: (i32, i32),
    pub max: (i32, i32),
    pub start: i64,
    pub stop: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Player {
    pub index: u16,
    /// `None` until the server has described this player.
    pub appearance: Option<Arc<Appearance>>,
    pub carried: Option<Box<Carried>>,
    pub entity: Entity,
}

impl Player {
    pub fn name(&self) -> &str {
        self.appearance.as_ref().map_or("", |a| &a.name)
    }

    pub(crate) fn set_appearance(&mut self, appearance: Arc<Appearance>) {
        self.entity.anims = appearance.anims;
        self.appearance = Some(appearance);
    }
}
