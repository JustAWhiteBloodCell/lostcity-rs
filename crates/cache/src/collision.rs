//! Which tiles block movement and sight, for one level of a build area.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, Weak},
};

/// Width and length of a build area in tiles.
pub const SIZE: usize = 104;

/// The eight directions around a tile, clockwise from north-west. A wall on side `d` of a tile sets
/// bit `d`, so the matching bit on the tile across it is always `(d + 4) & 7`.
const OFFSETS: [(i32, i32); 8] = [(-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0)];
const NORTH: u32 = 1;
const EAST: u32 = 3;
const SOUTH: u32 = 5;
const WEST: u32 = 7;

const BOUNDS: u32 = 0xff_ffff;
const SCENERY: u32 = 0x100;
/// Sight flags mirror the wall and scenery flags this many bits higher.
const SIGHT_SHIFT: u32 = 9;
const GROUND: u32 = 0x20_0000;
const BLOCKED: u32 = 0x28_0100;

const fn wall(side: u32) -> u32 {
    1 << (side & 7)
}

/// Flags that stop a step onto a tile whose given side (or corner) is crossed.
const fn entering(side: u32) -> u32 {
    BLOCKED | wall(side) | if side & 1 == 0 { wall(side + 7) | wall(side + 1) } else { 0 }
}

/// Which steps can be taken, as a bit for each tile of a column from south to north. That lets a whole
/// column take a step at once.
pub struct Steps {
    /// By direction and column.
    open: [[u128; SIZE]; 8],
}

impl Steps {
    fn new(flags: &[u32; SIZE * SIZE]) -> Box<Self> {
        let mut closed = [[0u128; SIZE]; 8];
        for (x, column) in flags.as_chunks::<SIZE>().0.iter().enumerate() {
            for (dir, closed) in closed.iter_mut().enumerate() {
                let flags = entering(dir as u32 + 4);
                closed[x] = column.iter().rev().fold(0, |bits, f| bits << 1 | (f & flags != 0) as u128);
            }
        }
        const ALL: u128 = (1 << SIZE) - 1;
        let mut open = [[0; SIZE]; 8];
        for (dir, open) in open.iter_mut().enumerate() {
            let (dx, dz) = OFFSETS[dir];
            // What a tile sees when it looks at the one north or south of it. Outside, all is closed.
            let ahead = |bits: u128| match dz { 1 => bits >> 1 | 1 << (SIZE - 1), -1 => bits << 1 & ALL | 1, _ => bits };
            for (x, open) in open.iter_mut().enumerate() {
                let Some(to) = x.checked_add_signed(dx as isize).filter(|&to| to < SIZE) else { continue };
                let mut shut = ahead(closed[dir][to]);
                if dir % 2 == 0 {
                    let (across, along) = (if dx < 0 { WEST } else { EAST }, if dz < 0 { SOUTH } else { NORTH });
                    shut |= closed[across as usize][to] | ahead(closed[along as usize][x]);
                }
                *open = !shut & ALL;
            }
        }
        Box::new(Steps { open })
    }

    /// The same as [`CollisionMap::can_step`], for tiles inside.
    #[inline]
    pub fn can(&self, x: usize, z: usize, dir: usize) -> bool {
        self.open[dir & 7][x] >> z & 1 != 0
    }

    /// One column of a direction.
    pub fn column(&self, dir: usize, x: usize) -> u128 {
        self.open[dir & 7][x]
    }

    /// Every tile that can be walked to from one, by column.
    pub fn flood(&self, x: usize, z: usize) -> [u128; SIZE] {
        let mut seen = [0u128; SIZE];
        if x >= SIZE || z >= SIZE {
            return seen;
        }
        seen[x] = 1 << z;
        // Columns that got new tiles.
        let mut fresh = 1u128 << x;
        while fresh != 0 {
            let x = fresh.trailing_zeros() as usize;
            fresh &= fresh - 1;
            let mut column = seen[x];
            let (north, south) = (self.open[NORTH as usize][x], self.open[SOUTH as usize][x]);
            // Going twice as far each time gets to the end of any run in seven steps. A way south leads
            // back north, but for the odd one-way step, which is why this repeats until nothing is new.
            loop {
                let (mut up, mut down, mut north, mut south) = (column, column, north, south);
                for far in [1, 2, 4, 8, 16, 32, 64] {
                    up |= (up & north) << far;
                    north &= north >> far;
                    down |= (down & south) >> far;
                    south &= south << far;
                }
                if up | down == column {
                    break;
                }
                column = up | down;
            }
            seen[x] = column;
            for (to, straight, north, south) in [(x.wrapping_sub(1), WEST, 0, 6), (x + 1, EAST, 2, 4)] {
                let Some(there) = seen.get_mut(to) else { continue };
                let new = column & self.open[straight as usize][x] | (column & self.open[north][x]) << 1 | (column & self.open[south][x]) >> 1;
                if new & !*there != 0 {
                    *there |= new;
                    fresh |= 1 << to;
                }
            }
        }
        seen
    }
}

/// Something that locs can be put on and taken off.
pub trait Ground {
    fn set(&mut self, x: i32, z: i32, flags: u32, on: bool);

    fn set_ground(&mut self, x: i32, z: i32, on: bool) {
        self.set(x, z, GROUND, on);
    }

    /// Adds or removes a loc with the given unrotated size.
    #[expect(clippy::too_many_arguments)]
    fn set_loc(&mut self, x: i32, z: i32, width: i32, length: i32, angle: u8, blockrange: bool, on: bool) {
        let flags = SCENERY | if blockrange { SCENERY << SIGHT_SHIFT } else { 0 };
        let (width, length) = if angle & 1 == 1 { (length, width) } else { (width, length) };
        for tx in x..x + width {
            for tz in z..z + length {
                self.set(tx, tz, flags, on);
            }
        }
    }

    /// Adds or removes a wall of shape 0 (straight), 1 and 3 (corners) or 2 (L).
    fn set_wall(&mut self, x: i32, z: i32, shape: u8, angle: u8, blockrange: bool, on: bool) {
        let side = wall_side(angle);
        let mut edge = |side: u32| {
            let side = side & 7;
            let (dx, dz) = OFFSETS[side as usize];
            for shift in [0, SIGHT_SHIFT].into_iter().take(1 + blockrange as usize) {
                self.set(x, z, wall(side) << shift, on);
                self.set(x + dx, z + dz, wall(side + 4) << shift, on);
            }
        };
        match shape {
            0 => edge(side),
            1 | 3 => edge(side + 1),
            2 => {
                edge(side);
                edge(side + 2);
            }
            _ => {}
        }
    }
}

/// Changes to a map, not made yet.
pub struct Patch<'a> {
    map: &'a CollisionMap,
    tiles: Vec<(usize, u32)>,
}

impl Ground for Patch<'_> {
    fn set(&mut self, x: i32, z: i32, flags: u32, on: bool) {
        if !inside(x, z) {
            return;
        }
        let tile = CollisionMap::index(x, z);
        let f = match self.tiles.iter_mut().find(|t| t.0 == tile) {
            Some((_, f)) => f,
            None => &mut self.tiles.push_mut((tile, self.map.flags[tile])).1,
        };
        *f = change(*f, flags, on);
    }
}

fn inside(x: i32, z: i32) -> bool {
    (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&z)
}

fn change(old: u32, flags: u32, on: bool) -> u32 {
    if on { old | flags } else { old & (BOUNDS & !flags) }
}

/// What a tile adds to the number that tells maps apart.
fn mark(tile: usize, flags: u32) -> u64 {
    let mut v = ((tile as u64) << 32 | flags as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    v = (v ^ v >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    v = (v ^ v >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    v ^ v >> 31
}

/// Maps in use, by a number that depends on all of their tiles. Sessions in one place see the same
/// doors open, so they can share what comes of it.
#[derive(Default)]
pub struct Variants(Mutex<HashMap<u64, Weak<CollisionMap>>>);

impl Variants {
    /// The map with some changes: one that is there already, if any.
    pub fn change(&self, map: &Arc<CollisionMap>, make: impl FnOnce(&mut Patch)) -> Arc<CollisionMap> {
        let mut patch = Patch { map, tiles: Vec::new() };
        make(&mut patch);
        let mut tiles = patch.tiles;
        tiles.retain(|&(tile, flags)| map.flags[tile] != flags);
        if tiles.is_empty() {
            return map.clone();
        }
        let id = tiles.iter().fold(map.id(), |id, &(tile, flags)| id ^ mark(tile, map.flags[tile]) ^ mark(tile, flags));
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(there) = known.get(&id).and_then(Weak::upgrade) {
            return there;
        }
        let mut new = CollisionMap::clone(map);
        for (tile, flags) in tiles {
            new.flags[tile] = flags;
        }
        let _ = new.id.set(id);
        let new = Arc::new(new);
        known.retain(|_, m| m.strong_count() > 0);
        known.insert(id, Arc::downgrade(&new));
        known.entry(map.id()).or_insert_with(|| Arc::downgrade(map));
        new
    }
}

pub struct CollisionMap {
    flags: [u32; SIZE * SIZE],
    id: OnceLock<u64>,
    /// Made when first asked for after a change.
    steps: OnceLock<Box<Steps>>,
}

impl Clone for CollisionMap {
    /// Copies are made to be changed, so what follows from the flags stays behind.
    fn clone(&self) -> Self {
        CollisionMap { flags: self.flags, id: OnceLock::new(), steps: OnceLock::new() }
    }
}

impl Default for CollisionMap {
    fn default() -> Self {
        let mut flags = [0; SIZE * SIZE];
        for i in 0..SIZE {
            for edge in [i, (SIZE - 1) * SIZE + i, i * SIZE, i * SIZE + SIZE - 1] {
                flags[edge] = BOUNDS;
            }
        }
        CollisionMap { flags, id: OnceLock::new(), steps: OnceLock::new() }
    }
}

impl Ground for CollisionMap {
    fn set(&mut self, x: i32, z: i32, flags: u32, on: bool) {
        if inside(x, z) {
            self.steps.take();
            self.id.take();
            let f = &mut self.flags[Self::index(x, z)];
            *f = change(*f, flags, on);
        }
    }
}

impl CollisionMap {
    pub const fn index(x: i32, z: i32) -> usize {
        x as usize * SIZE + z as usize
    }

    /// Raw flags, `BOUNDS` outside the area.
    #[inline]
    pub fn get(&self, x: i32, z: i32) -> u32 {
        if inside(x, z) { self.flags[Self::index(x, z)] } else { BOUNDS }
    }

    pub fn steps(&self) -> &Steps {
        self.steps.get_or_init(|| Steps::new(&self.flags))
    }

    /// Nearly all upper floors are empty, and can be the same one.
    pub fn share(self) -> Arc<CollisionMap> {
        static EMPTY: LazyLock<Arc<CollisionMap>> = LazyLock::new(Arc::default);
        if self.flags == EMPTY.flags { EMPTY.clone() } else { Arc::new(self) }
    }

    fn id(&self) -> u64 {
        *self.id.get_or_init(|| self.flags.iter().enumerate().fold(0, |id, (tile, &flags)| id ^ mark(tile, flags)))
    }

    /// Whether a one-tile entity may step from a tile in direction `dir` (an index into the eight
    /// directions, clockwise from north-west).
    #[inline]
    pub fn can_step(&self, x: i32, z: i32, dir: usize) -> bool {
        let (dx, dz) = OFFSETS[dir];
        let from = dir as u32 + 4;
        if self.get(x + dx, z + dz) & entering(from) != 0 {
            return false;
        }
        // A diagonal step also needs both orthogonal neighbours to be open.
        dir % 2 == 1 || (self.get(x + dx, z) & entering(if dx < 0 { EAST } else { WEST }) == 0 && self.get(x, z + dz) & entering(if dz < 0 { NORTH } else { SOUTH }) == 0)
    }

    /// Whether someone at `(x, z)` can use a wall or wall decoration at `(tx, tz)`.
    pub fn reaches_wall(&self, x: i32, z: i32, tx: i32, tz: i32, shape: u8, angle: u8) -> bool {
        if (x, z) == (tx, tz) {
            return true;
        }
        let Some(side) = [NORTH, EAST, SOUTH, WEST].into_iter().find(|&s| OFFSETS[s as usize] == (x - tx, z - tz)) else { return false };
        let own = wall_side(angle);
        let here = self.get(x, z);
        // Only a wall between the two tiles matters for shapes that can be used from outside.
        let unwalled = here & wall(side + 4) == 0;
        let open = here & (BLOCKED | wall(side + 4)) == 0;
        match shape {
            0 => side == own || (side != (own + 4) & 7 && open) ,
            2 => side == own || side == (own + 2) & 7 || open,
            6 | 7 => {
                let own = if shape == 7 { own + 4 } else { own };
                (side == (own + 4) & 7 || side == (own + 6) & 7) && unwalled
            }
            8 | 9 => unwalled,
            _ => false,
        }
    }

    /// Whether someone at `(x, z)` can use something `width` by `length` tiles at `(tx, tz)`.
    /// `blocked_sides` has a bit per side that cannot be used (1 north, 2 east, 4 south, 8 west).
    #[expect(clippy::too_many_arguments)]
    pub fn reaches_loc(&self, x: i32, z: i32, tx: i32, tz: i32, width: i32, length: i32, blocked_sides: u8) -> bool {
        let (in_x, in_z) = ((tx..tx + width).contains(&x), (tz..tz + length).contains(&z));
        let here = self.get(x, z);
        let side = |bit: u8, facing: u32| here & wall(facing) == 0 && blocked_sides & bit == 0;
        (in_x && in_z)
            || (in_z && x == tx - 1 && side(8, EAST))
            || (in_z && x == tx + width && side(2, WEST))
            || (in_x && z == tz - 1 && side(4, NORTH))
            || (in_x && z == tz + length && side(1, SOUTH))
    }
}

/// The side a straight wall is on: angles count west, north, east, south.
const fn wall_side(angle: u8) -> u32 {
    (WEST + 2 * (angle as u32 & 3)) & 7
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_maps_are_shared() {
        let (variants, map) = (Variants::default(), Arc::new(CollisionMap::default()));
        let door = |map: &Arc<CollisionMap>, x, on| variants.change(map, |p| p.set_wall(x, 9, 0, 1, true, on));
        let (one, other) = (door(&door(&map, 5, true), 20, true), door(&door(&map, 20, true), 5, true));
        assert!(Arc::ptr_eq(&one, &other) && !Arc::ptr_eq(&one, &map));
        assert_eq!((one.can_step(5, 9, 1), one.can_step(6, 9, 1), one.steps().can(5, 9, 1)), (false, true, false));
        assert!(Arc::ptr_eq(&door(&door(&one, 5, false), 20, false), &map));
        // A tree that leaves a stump blocks as before.
        assert!(Arc::ptr_eq(&variants.change(&one, |p| { p.set_wall(5, 9, 0, 1, true, false); p.set_wall(5, 9, 0, 1, true, true); }), &one));
    }

    #[test]
    fn steps_agree_with_flags() {
        let mut map = CollisionMap::default();
        let mut state = 7u32;
        let mut below = |n: i32| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as i32 % n
        };
        for round in 0..20 {
            for _ in 0..150 {
                map.set_wall(below(104), below(104), below(4) as u8, below(4) as u8, false, true);
                map.set_ground(below(104), below(104), below(4) != 0);
            }
            let steps = map.steps();
            for (x, z) in (0..SIZE).flat_map(|x| (0..SIZE).map(move |z| (x, z))) {
                for dir in 0..8 {
                    assert_eq!(steps.can(x, z, dir), map.can_step(x as i32, z as i32, dir), "{x} {z} {dir}");
                }
            }
            let from = (below(104), below(104));
            let mut seen = [0u128; SIZE];
            let mut queue = vec![from];
            seen[from.0 as usize] |= 1 << from.1;
            while let Some((x, z)) = queue.pop() {
                for (dir, (dx, dz)) in OFFSETS.into_iter().enumerate() {
                    let to = (x + dx, z + dz);
                    if map.can_step(x, z, dir) && seen[to.0 as usize] >> to.1 & 1 == 0 {
                        seen[to.0 as usize] |= 1 << to.1;
                        queue.push(to);
                    }
                }
            }
            assert!(steps.flood(from.0 as usize, from.1 as usize) == seen, "round {round} from {from:?}");
        }
    }
}
