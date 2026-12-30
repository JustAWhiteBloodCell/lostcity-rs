use crate::{Target, Appearance, Npc, Player, Ui};
use crate::event::Message;
use lc_cache::{Assets, CollisionMap, Layer, Loc, SIZE, Scene, config::{Configs, LocType}};
use std::sync::LazyLock;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stat {
    pub xp: i32,
    /// Current level, including boosts and drains.
    pub level: u8,
    /// Level that the experience gives.
    pub base: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Friend {
    pub hash: i64,
    pub name: String,
    /// 0 when offline.
    pub world: u8,
}

/// An item stack on the ground, in world tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroundItem {
    pub level: u8,
    pub x: i32,
    pub z: i32,
    pub id: u16,
    pub count: i32,
}

/// A loc that differs from the map, such as an open door. Coordinates are world tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocChange {
    pub level: u8,
    pub x: i32,
    pub z: i32,
    pub layer: Layer,
    /// What is there now, as (id, shape, angle); `None` for nothing.
    pub loc: Option<(u16, u8, u8)>,
    /// Cycle at which it takes effect.
    pub start: i64,
    /// Cycle at which the original returns, if it does by itself.
    pub end: Option<i64>,
    pub(crate) applied: bool,
}

/// A loc that plays an animation once. Coordinates are world tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocMotion {
    pub level: u8,
    pub x: i32,
    pub z: i32,
    pub shape: u8,
    pub angle: u8,
    pub anim: u16,
    pub start: i64,
}

impl LocChange {
    /// Whether it shows now.
    pub fn is_applied(&self) -> bool {
        self.applied
    }

    fn key(&self) -> (u8, i32, i32, Layer) {
        (self.level, self.x, self.z, self.layer)
    }
}

/// A loc in the world. Coordinates are world tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacedLoc {
    pub id: u16,
    pub level: u8,
    pub x: i32,
    pub z: i32,
    pub shape: u8,
    pub angle: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Npc(u16),
    Player(u16),
    /// A world tile, with an offset inside it (of 128) and a height.
    Tile { x: i32, z: i32, offset: (u8, u8), height: u8 },
}

/// A projectile in flight. Tiles are world coordinates, times are cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Projectile {
    pub spotanim: u16,
    pub level: u8,
    pub from: (i32, i32),
    pub to: (i32, i32),
    /// Raw target: positive for an NPC (index + 1), negative for a player, 0 for none.
    pub target: i32,
    pub start_height: i32,
    pub end_height: i32,
    pub start: i64,
    pub end: i64,
    pub angle: u8,
    pub start_distance: u8,
}

/// An effect at a fixed place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapAnim {
    pub spotanim: u16,
    pub level: u8,
    pub tile: (i32, i32),
    pub height: i32,
    pub start: i64,
}

/// A camera the server controls, in tiles of the build area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameraTarget {
    pub x: u8,
    pub z: u8,
    pub height: u16,
    pub speed: u8,
    pub acceleration: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Camera {
    /// Whether the server controls the camera.
    pub cinematic: bool,
    pub look_at: CameraTarget,
    pub move_to: CameraTarget,
    /// Per axis: random range, amplitude and rate.
    pub shake: [Option<(u8, u8, u8)>; 5],
}

/// What the server says about the account right after login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Welcome {
    /// IPv4 address of the last login, 0 if this is the first.
    pub last_address: u32,
    pub days_since_login: u16,
    /// 200 if there are no recovery questions, 201 to say nothing about them.
    pub days_since_recovery_change: u8,
    pub unread_messages: u16,
    /// A member on a world without member benefits.
    pub members_elsewhere: bool,
}

/// Damage that someone took. Whoever has no target here is the player.
#[derive(Debug, Clone, Copy)]
pub struct Blow {
    pub tick: u64,
    pub from: Option<Target>,
    pub to: Option<Target>,
    pub damage: u8,
    pub health: u8,
}

/// What happened to the player, for those who only look now and then. Times are in ticks of `ticks`.
#[derive(Debug, Clone, Default)]
pub struct Record {
    /// Ticks since the session began.
    pub ticks: u64,
    pub deaths: u32,
    pub respawns: u32,
    pub died: Option<u64>,
    /// How often the server stopped a walk, and how often it did so while the player stood still, which
    /// is how it refuses things.
    pub stops: (u32, Option<u64>),
    pub refusals: (u32, Option<u64>),
    pub(crate) tile: (i32, i32),
    pub(crate) moved: bool,
    /// Only kept once someone asked for it.
    pub blows: Option<VecDeque<Blow>>,
}

impl Record {
    pub(crate) fn blow(&mut self, from: Option<Target>, to: Option<Target>, (damage, health): (u8, u8)) {
        let tick = self.ticks;
        if let Some(blows) = &mut self.blows {
            if blows.len() == 50 {
                blows.pop_front();
            }
            blows.push_back(Blow { tick, from, to, damage, health });
        }
    }
}

/// Everything the server has told one player.
pub struct Game {
    pub record: Record,
    pub me: Player,
    /// Players and NPCs in view, in the server's order.
    pub players: Vec<Box<Player>>,
    pub npcs: Vec<Box<Npc>>,
    pub(crate) appearances: HashMap<u16, Arc<Appearance>>,

    /// Own player index.
    pub pid: u16,
    pub members: bool,
    pub staff_level: u8,
    pub level: u8,
    pub multi_combat: bool,
    pub run_energy: u8,
    pub run_weight: i32,
    pub stats: [Stat; 25],
    pub varps: Box<[i32]>,
    /// Varps as the server last sent them; clients change some on their own.
    pub(crate) varps_server: Box<[i32]>,
    pub player_ops: [Option<(String, bool)>; 5],
    pub hint: Option<Hint>,
    /// Cycle at which the server restarts.
    pub reboot_at: Option<i64>,
    pub minimap_state: u8,
    pub welcome: Option<Welcome>,
    /// World tile the player was last sent to, until they arrive or the server stops them.
    pub destination: Option<(i32, i32)>,
    pub camera: Camera,

    pub ui: Ui,
    pub messages: VecDeque<Message>,
    /// Public, private and trade filter: 0 on, 1 friends, 2 off, 3 hide.
    pub chat_modes: [u8; 3],
    pub friends: Vec<Friend>,
    pub friend_status: u8,
    pub ignores: Vec<i64>,
    pub(crate) private_ids: VecDeque<i32>,

    /// Zone the build area is centred on, and world coordinates of its corner.
    pub centre_zone: (i32, i32),
    pub base: (i32, i32),
    /// `None` while the map is loading.
    pub scene: Option<Arc<Scene>>,
    /// Starts as the scene's and is copied per level when something changes.
    pub collision: [Arc<CollisionMap>; 4],
    pub loc_changes: Vec<LocChange>,
    /// Goes up whenever [`Game::locs`] or what they show as may have changed.
    pub loc_revision: u64,
    pub ground_items: Vec<GroundItem>,
    pub projectiles: Vec<Projectile>,
    pub map_anims: Vec<MapAnim>,
    /// Recent animations of locs, oldest first. Only sessions that animate keep them.
    pub loc_motions: Vec<LocMotion>,
    /// Zone that zone packets refer to, in tiles of the build area.
    pub(crate) zone: (i32, i32),
    pub(crate) awaiting_players: bool,
}

impl Game {
    /// Whether the server named a map that is not there yet, as after a login or a teleport.
    pub fn is_loading(&self) -> bool {
        self.scene.is_none() && self.centre_zone != (0, 0)
    }

    pub(crate) fn new(assets: &Assets) -> Self {
        let varps = vec![0; assets.config.varps.len()].into_boxed_slice();
        Game {
            record: Record::default(),
            me: Player::default(),
            players: Vec::new(),
            npcs: Vec::new(),
            appearances: HashMap::new(),
            pid: 0,
            members: false,
            staff_level: 0,
            level: 0,
            multi_combat: false,
            run_energy: 0,
            run_weight: 0,
            stats: Default::default(),
            varps_server: varps.clone(),
            varps,
            player_ops: Default::default(),
            hint: None,
            reboot_at: None,
            minimap_state: 0,
            welcome: None,
            destination: None,
            camera: Camera::default(),
            ui: Ui::default(),
            messages: VecDeque::new(),
            chat_modes: [0; 3],
            friends: Vec::new(),
            friend_status: 0,
            ignores: Vec::new(),
            private_ids: VecDeque::new(),
            centre_zone: (0, 0),
            base: (0, 0),
            scene: None,
            collision: std::array::from_fn(|_| CollisionMap::default().share()),
            loc_changes: Vec::new(),
            loc_revision: 0,
            ground_items: Vec::new(),
            projectiles: Vec::new(),
            map_anims: Vec::new(),
            loc_motions: Vec::new(),
            zone: (0, 0),
            awaiting_players: false,
        }
    }

    pub fn npc(&self, index: u16) -> Option<&Npc> {
        self.npcs.iter().find(|n| n.index == index).map(|n| &**n)
    }

    pub fn player(&self, index: u16) -> Option<&Player> {
        if index == self.pid { Some(&self.me) } else { self.players.iter().find(|p| p.index == index).map(|p| &**p) }
    }

    /// World tile to build area tile, if inside.
    pub fn to_local(&self, x: i32, z: i32) -> Option<(u8, u8)> {
        let (x, z) = (x - self.base.0, z - self.base.1);
        let inside = |v| (0..SIZE as i32).contains(&v);
        (inside(x) && inside(z)).then_some((x as u8, z as u8))
    }

    fn local_loc_at(&self, level: u8, x: i32, z: i32, layer: Layer) -> Option<Loc> {
        let (lx, lz) = self.to_local(x, z)?;
        match self.loc_changes.iter().find(|c| c.applied && c.key() == (level, x, z, layer)) {
            Some(c) => c.loc.map(|(id, shape, angle)| Loc { id, level, x: lx, z: lz, shape, angle }),
            None => self.scene.as_ref()?.loc_at(level, lx, lz, layer),
        }
    }

    fn placed(&self, l: Loc) -> PlacedLoc {
        PlacedLoc { id: l.id, level: l.level, x: l.x as i32 + self.base.0, z: l.z as i32 + self.base.1, shape: l.shape, angle: l.angle }
    }

    /// What is on one layer of a world tile right now, including changes.
    pub fn loc_at(&self, level: u8, x: i32, z: i32, layer: Layer) -> Option<PlacedLoc> {
        self.local_loc_at(level, x, z, layer).map(|l| self.placed(l))
    }

    /// Finds a loc by its south-west tile and id on the player's level.
    pub fn find_loc(&self, x: i32, z: i32, id: u16) -> Option<PlacedLoc> {
        Layer::ALL.into_iter().filter_map(|layer| self.loc_at(self.level, x, z, layer)).find(|l| l.id == id)
    }

    /// Every loc on the player's level, including changes.
    pub fn locs(&self) -> impl Iterator<Item = PlacedLoc> {
        let map = self.scene.iter().flat_map(|s| s.locs()).filter(|l| l.level == self.level).map(|&l| self.placed(l));
        let unchanged = map.filter(|l| !self.loc_changes.iter().any(|c| c.applied && c.key() == (l.level, l.x, l.z, Layer::of_shape(l.shape))));
        let new = self.loc_changes.iter().filter(|c| c.applied && c.level == self.level);
        unchanged.chain(new.filter_map(|c| self.loc_at(c.level, c.x, c.z, c.layer)))
    }

    /// The type a loc currently shows as: some depend on a varbit. `None` if it shows nothing.
    pub fn resolve_loc<'a>(&self, id: u16, config: &'a Configs) -> Option<&'a LocType> {
        config.locs.get(self.shown_loc(id, config)? as usize)
    }

    /// The id of that type.
    pub fn shown_loc(&self, id: u16, config: &Configs) -> Option<u16> {
        config.shown_loc(id, &self.varps)
    }

    /// Replaces what blocks movement on one layer of a tile.
    fn swap_collision(&mut self, change: &LocChange, new: Option<(u16, u8, u8)>, config: &Configs) {
        let Some((x, z)) = self.to_local(change.x, change.z) else { return };
        let old = self.local_loc_at(change.level, change.x, change.z, change.layer);
        let new = new.map(|(id, shape, angle)| Loc { id, level: change.level, x, z, shape, angle });
        if old == new {
            return;
        }
        let Some(scene) = &self.scene else { return };
        let map = &mut self.collision[change.level as usize & 3];
        *map = scene.variants.change(map, |patch| {
            for (loc, on) in [(old, false), (new, true)] {
                if let Some(loc) = loc
                    && let Some(kind) = config.locs.get(loc.id as usize)
                {
                    loc.apply(kind, patch, on);
                }
            }
        });
    }

    /// Records a change of one layer of a tile, replacing an earlier one once it starts.
    pub(crate) fn change_loc(&mut self, mut change: LocChange, now: i64, config: &Configs) {
        self.loc_revision += 1;
        self.loc_changes.retain(|c| c.applied || c.key() != change.key());
        if change.start <= now {
            self.start_change(&mut change, config);
        }
        if change.applied {
            self.loc_changes.retain(|c| c.key() != change.key());
        }
        self.loc_changes.push(change);
        self.forget_unchanged();
    }

    fn start_change(&mut self, change: &mut LocChange, config: &Configs) {
        // Edge tiles never change, and nothing can be applied before the map is there.
        let inside = self.to_local(change.x, change.z).is_some_and(|(x, z)| (1..=102).contains(&x) && (1..=102).contains(&z));
        if self.scene.is_some() && inside {
            self.swap_collision(change, change.loc, config);
            change.applied = true;
        }
    }

    /// Drops changes that ended up equal to the map.
    fn forget_unchanged(&mut self) {
        let Some(scene) = self.scene.clone() else { return };
        let base = self.base;
        self.loc_changes.retain(|c| {
            let original = scene.loc_at(c.level, (c.x - base.0) as u8, (c.z - base.1) as u8, c.layer).map(|l| (l.id, l.shape, l.angle));
            !(c.applied && c.end.is_none() && c.loc == original)
        });
    }

    /// Reverts changes for which `ended` holds to what the map has.
    pub(crate) fn revert_locs(&mut self, config: &Configs, ended: impl Fn(&LocChange) -> bool) {
        let mut i = 0;
        while i < self.loc_changes.len() {
            let change = self.loc_changes[i];
            if !ended(&change) {
                i += 1;
                continue;
            }
            self.loc_revision += 1;
            if change.applied
                && let (Some(scene), Some((x, z))) = (self.scene.clone(), self.to_local(change.x, change.z))
            {
                let original = scene.loc_at(change.level, x, z, change.layer).map(|l| (l.id, l.shape, l.angle));
                self.swap_collision(&change, original, config);
            }
            self.loc_changes.remove(i);
        }
    }

    /// Applies and ends timed changes, and drops finished effects. Returns whether that changed more
    /// than effects.
    pub(crate) fn advance(&mut self, now: i64, config: &Configs) -> bool {
        let mut changed = false;
        if self.scene.is_some() && self.loc_changes.iter().any(|c| !c.applied && c.start <= now || c.end.is_some_and(|e| e <= now)) {
            self.revert_locs(config, |c| c.end.is_some_and(|e| e <= now));
            let due: Vec<_> = self.loc_changes.iter().filter(|c| !c.applied && c.start <= now).copied().collect();
            for change in due {
                self.change_loc(change, now, config);
            }
            changed = true;
        }
        if self.destination == Some(self.me.entity.tile()) {
            self.destination = None;
            changed = true;
        }
        self.projectiles.retain(|p| p.end >= now);
        // The longest effects last a few seconds; a renderer hides them earlier by frame count.
        self.map_anims.retain(|a| a.start + 500 >= now);
        // A renderer only needs to see each once.
        self.loc_motions.retain(|m| m.start + 100 >= now);
        changed
    }

    /// Starts keeping what a renderer needs about everyone, or stops.
    pub(crate) fn animate(&mut self, on: bool, now: i64, config: &Configs) {
        for player in self.players.iter_mut().map(|p| &mut **p).chain([&mut self.me]) {
            if on { player.animate(now) } else { player.entity.motion = None }
        }
        for npc in &mut self.npcs {
            if on { npc.animate(now, config) } else { npc.entity.motion = None }
        }
    }

    /// Switches to a loaded scene. Permanent changes carry over, timed ones are dropped.
    pub(crate) fn enter_scene(&mut self, scene: Arc<Scene>, config: &Configs) {
        self.loc_revision += 1;
        self.collision = scene.collision.clone();
        self.scene = Some(scene);
        self.projectiles.clear();
        self.map_anims.clear();
        self.loc_motions.clear();
        for change in std::mem::take(&mut self.loc_changes) {
            if change.end.is_none() {
                self.change_loc(LocChange { applied: false, ..change }, i64::MAX, config);
            }
        }
    }

    /// Moves the most valuable item of a tile to the front, as it is drawn on top.
    pub(crate) fn sort_tile(&mut self, level: u8, x: i32, z: i32, config: &Configs) {
        let here = |i: &GroundItem| (i.level, i.x, i.z) == (level, x, z);
        let Some(first) = self.ground_items.iter().position(here) else { return };
        let (mut top, mut top_cost) = (first, i32::MIN);
        for (i, item) in self.ground_items.iter().enumerate().skip(first).filter(|(_, i)| here(i)) {
            let cost = config.objs.get(item.id as usize).map_or(0, |o| if o.stackable { o.cost.wrapping_mul(item.count + 1) } else { o.cost });
            if cost > top_cost {
                (top, top_cost) = (i, cost);
            }
        }
        self.ground_items[first..=top].rotate_right(1);
    }
}

/// Experience needed for level 2 and up.
pub(crate) const XP: [i32; 99] = {
    // 300 * 2^(level / 7), truncated together with the level, as the client computes it.
    let mut table = [0; 99];
    let (mut i, mut total) = (0, 0i64);
    while i < table.len() {
        let level = i as u32 + 1;
        // 2^(1/7) in 1.62 fixed point is precise enough to truncate every term correctly.
        const ROOT: u128 = 5_091_714_173_301_814_673;
        let mut power: u128 = 1 << 62;
        let mut k = 0;
        while k < level % 7 {
            power = (power * ROOT) >> 62;
            k += 1;
        }
        total += level as i64 + ((300u128 * (power << (level / 7))) >> 62) as i64;
        table[i] = (total / 4) as i32;
        i += 1;
    }
    table
};

/// Level reached at an amount of experience.
pub(crate) fn level_for(xp: i32, rs_sdk: bool) -> u8 {
    let table = if rs_sdk { &RS_SDK_XP } else { &XP };
    table[..98].partition_point(|&need| xp >= need) as u8 + 1
}

/// Worlds of rs-sdk need less for the higher levels: 998,458 for level 99.
static RS_SDK_XP: LazyLock<[i32; 99]> = LazyLock::new(|| {
    let mut sum = 0;
    std::array::from_fn(|i| {
        let level = (i + 1) as f64;
        sum += (level + 2f64.powf(level / 10.0) * 300.0) as i32;
        sum / 4
    })
});

#[cfg(test)]
mod tests {
    use super::level_for;

    #[test]
    fn levels() {
        for (xp, level) in [(0, 1), (82, 1), (83, 2), (1_153, 9), (1_154, 10), (101_333, 50), (737_627, 70), (13_034_430, 98), (13_034_431, 99), (200_000_000, 99)] {
            assert_eq!(level_for(xp, false), level, "{xp}");
        }
        for (xp, level) in [(0, 1), (79, 1), (80, 2), (998_457, 98), (998_458, 99)] {
            assert_eq!(level_for(xp, true), level, "{xp}");
        }
    }
}
