//! What stands where, and how to get past it: collision flags, single steps, lines of sight and
//! path finding. Everything here has to agree with the original to the tile.

#[allow(dead_code)]
pub mod flag {
    pub const OPEN: u32 = 0;
    pub const WALL_NORTH_WEST: u32 = 0x1;
    pub const WALL_NORTH: u32 = 0x2;
    pub const WALL_NORTH_EAST: u32 = 0x4;
    pub const WALL_EAST: u32 = 0x8;
    pub const WALL_SOUTH_EAST: u32 = 0x10;
    pub const WALL_SOUTH: u32 = 0x20;
    pub const WALL_SOUTH_WEST: u32 = 0x40;
    pub const WALL_WEST: u32 = 0x80;
    pub const LOC: u32 = 0x100;
    /// How far left a wall flag moves to say that it stops projectiles too.
    pub const PROJECTILE_SHIFT: u32 = 9;
    pub const LOC_PROJ_BLOCKER: u32 = LOC << PROJECTILE_SHIFT;
    pub const NPC_OCC: u32 = 0x80000;
    pub const BLOCK_NPC_AND_PLAYERS: u32 = 0x100000;
    pub const FLOOR: u32 = 0x200000;
    pub const PLAYER_OCC: u32 = 0x400000;
    pub const ROOF: u32 = 0x8000_0000;
    pub const WALK_BLOCKED: u32 = 0x240100;
    pub const BLOCK_WEST: u32 = 0x240108;
    pub const BLOCK_EAST: u32 = 0x240180;
    pub const BLOCK_SOUTH: u32 = 0x240102;
    pub const BLOCK_NORTH: u32 = 0x240120;
    pub const BLOCK_SOUTH_WEST: u32 = 0x24010e;
    pub const BLOCK_SOUTH_EAST: u32 = 0x240183;
    pub const BLOCK_NORTH_WEST: u32 = 0x240138;
    pub const BLOCK_NORTH_EAST: u32 = 0x2401e0;
    pub const BLOCK_NORTH_AND_SOUTH_EAST: u32 = 0x24013e;
    pub const BLOCK_NORTH_AND_SOUTH_WEST: u32 = 0x2401e3;
    pub const BLOCK_NORTH_EAST_AND_WEST: u32 = 0x24018f;
    pub const BLOCK_SOUTH_EAST_AND_WEST: u32 = 0x2401f8;
    /// What a tile outside the map reads as.
    pub const NULL: u32 = 0x7fff_ffff;
}
use flag::*;

/// Which tiles something may stand on, beyond not walking into things.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Terrain {
    Normal,
    /// Only on blocked floor, as fish swim.
    Blocked,
    Indoors,
    Outdoors,
    /// Over water and fences, stopped only by what stops arrows.
    Sight,
}

impl Terrain {
    fn allows(self, tile: u32, block: u32) -> bool {
        match self {
            Terrain::Normal => tile & block == 0,
            Terrain::Blocked => tile & (block & !FLOOR) == 0 && tile & FLOOR != 0,
            Terrain::Indoors => tile & block == 0 && tile & ROOF != 0,
            Terrain::Outdoors => tile & (block | ROOF) == 0,
            Terrain::Sight => tile & (block & 0x1ff) << PROJECTILE_SHIFT == 0,
        }
    }
}

/// The four slots a loc can take on a tile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    Wall,
    WallDecor,
    Ground,
    GroundDecor,
}

pub fn shape_layer(shape: i32) -> Layer {
    match shape {
        0..=3 => Layer::Wall,
        4..=8 => Layer::WallDecor,
        22 => Layer::GroundDecor,
        _ => Layer::Ground,
    }
}

/// The shape that stands for an entity (reach its edge, never its inside).
pub const SHAPE_ENTITY: i32 = -2;
/// The shape that stands for a bare tile.
pub const SHAPE_TILE: i32 = -1;

/// An area on the map: its south-west tile and its size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Area {
    pub x: i32,
    pub z: i32,
    pub width: i32,
    pub length: i32,
}

impl Area {
    pub fn new(x: i32, z: i32, width: i32, length: i32) -> Self {
        Area { x, z, width, length }
    }
    pub fn tile(x: i32, z: i32) -> Self {
        Area { x, z, width: 1, length: 1 }
    }
    pub fn intersects(&self, o: &Area) -> bool {
        o.x < self.x + self.width && o.x + o.width > self.x && o.z < self.z + self.length && o.z + o.length > self.z
    }
    /// The tile of this area nearest to `o`'s corner.
    pub fn closest(&self, o: &Area) -> (i32, i32) {
        let near = |at: i32, size: i32, to: i32| if to <= at { at } else { to.min(at + size - 1) };
        (near(self.x, self.width, o.x), near(self.z, self.length, o.z))
    }
    pub fn distance(&self, o: &Area) -> i32 {
        let (a, b) = (self.closest(o), o.closest(self));
        (a.0 - b.0).abs().max((a.1 - b.1).abs())
    }
}

/// How a loc is approached: its shape, how it is turned and which sides are closed.
#[derive(Clone, Copy, Debug)]
pub struct Approach {
    pub shape: i32,
    pub angle: i32,
    pub closed_sides: u32,
}

impl Approach {
    pub const ENTITY: Approach = Approach { shape: SHAPE_ENTITY, angle: 0, closed_sides: 0 };
    pub const TILE: Approach = Approach { shape: SHAPE_TILE, angle: 0, closed_sides: 0 };
}

struct Square {
    tiles: Box<[u32; 4096]>,
    /// One bit for each zone that exists.
    zones: u64,
}

const SEARCH: i32 = 128;
const RING: usize = 4096;
const FAR: i32 = 99_999_999;

pub struct Collision {
    squares: Vec<u32>,
    blocks: Vec<Square>,
    /// Without members, nobody may step outside these zones.
    pub limits: Option<std::collections::HashSet<u32>>,
    directions: Box<[u8]>,
    distances: Box<[i32]>,
    ring: Box<[(i32, i32)]>,
}

impl Default for Collision {
    fn default() -> Self {
        Self::new()
    }
}

impl Collision {
    pub fn new() -> Self {
        let cells = (SEARCH * SEARCH) as usize;
        Collision {
            squares: vec![0; 256 * 256 * 4],
            blocks: Vec::new(),
            limits: None,
            directions: vec![0; cells].into(),
            distances: vec![FAR; cells].into(),
            ring: vec![(0, 0); RING].into(),
        }
    }

    fn square(x: i32, z: i32, level: i32) -> usize {
        ((z >> 6) & 0xff | ((x >> 6) & 0xff) << 8 | (level & 3) << 16) as usize
    }
    fn tile(x: i32, z: i32) -> usize {
        ((x & 63) << 6 | z & 63) as usize
    }
    fn zone(x: i32, z: i32) -> u64 {
        1 << ((x >> 3) & 7 | ((z >> 3) & 7) << 3)
    }

    pub fn allocate(&mut self, x: i32, z: i32, level: i32) -> &mut u32 {
        let at = Self::square(x, z, level);
        if self.squares[at] == 0 {
            self.blocks.push(Square { tiles: Box::new([0; 4096]), zones: 0 });
            self.squares[at] = self.blocks.len() as u32;
        }
        let block = &mut self.blocks[self.squares[at] as usize - 1];
        block.zones |= Self::zone(x, z);
        &mut block.tiles[Self::tile(x, z)]
    }

    pub fn is_allocated(&self, x: i32, z: i32, level: i32) -> bool {
        let at = self.squares[Self::square(x, z, level)];
        at != 0 && self.blocks[at as usize - 1].zones & Self::zone(x, z) != 0
    }

    #[inline]
    pub fn get(&self, x: i32, z: i32, level: i32) -> u32 {
        match self.squares[Self::square(x, z, level)] {
            0 => NULL,
            at => {
                let block = &self.blocks[at as usize - 1];
                if block.zones & Self::zone(x, z) == 0 { NULL } else { block.tiles[Self::tile(x, z)] }
            }
        }
    }

    pub fn is_flagged(&self, x: i32, z: i32, level: i32, masks: u32) -> bool {
        self.is_allocated(x, z, level) && self.get(x, z, level) & masks != 0
    }

    pub fn change(&mut self, x: i32, z: i32, level: i32, mask: u32, add: bool) {
        let tile = self.allocate(x, z, level);
        if add {
            *tile |= mask;
        } else {
            *tile &= !mask;
        }
    }

    pub fn change_area(&mut self, area: Area, level: i32, mask: u32, add: bool) {
        for z in area.z..area.z + area.length {
            for x in area.x..area.x + area.width {
                self.change(x, z, level, mask, add);
            }
        }
    }

    /// Puts down or takes away what a loc blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn change_loc(&mut self, shape: i32, angle: i32, range: bool, width: i32, length: i32, active: bool, x: i32, z: i32, level: i32, add: bool) {
        match shape_layer(shape) {
            Layer::Wall => self.change_wall(x, z, level, angle, shape, range, add),
            Layer::Ground => {
                let mask = LOC | if range { LOC_PROJ_BLOCKER } else { 0 };
                let (w, l) = if angle & 1 == 1 { (length, width) } else { (width, length) };
                self.change_area(Area::new(x, z, w, l), level, mask, add);
            }
            Layer::GroundDecor if active => self.change(x, z, level, FLOOR, add),
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn change_wall(&mut self, x: i32, z: i32, level: i32, angle: i32, shape: i32, range: bool, add: bool) {
        // Each piece of wall is written on both tiles that it stands between.
        let parts: &[(i32, i32, u32)] = match (shape, angle) {
            (0, 0) => &[(0, 0, WALL_WEST), (-1, 0, WALL_EAST)],
            (0, 1) => &[(0, 0, WALL_NORTH), (0, 1, WALL_SOUTH)],
            (0, 2) => &[(0, 0, WALL_EAST), (1, 0, WALL_WEST)],
            (0, 3) => &[(0, 0, WALL_SOUTH), (0, -1, WALL_NORTH)],
            (1 | 3, 0) => &[(0, 0, WALL_NORTH_WEST), (-1, 1, WALL_SOUTH_EAST)],
            (1 | 3, 1) => &[(0, 0, WALL_NORTH_EAST), (1, 1, WALL_SOUTH_WEST)],
            (1 | 3, 2) => &[(0, 0, WALL_SOUTH_EAST), (1, -1, WALL_NORTH_WEST)],
            (1 | 3, 3) => &[(0, 0, WALL_SOUTH_WEST), (-1, -1, WALL_NORTH_EAST)],
            (2, 0) => &[(0, 0, WALL_NORTH | WALL_WEST), (-1, 0, WALL_EAST), (0, 1, WALL_SOUTH)],
            (2, 1) => &[(0, 0, WALL_NORTH | WALL_EAST), (0, 1, WALL_SOUTH), (1, 0, WALL_WEST)],
            (2, 2) => &[(0, 0, WALL_SOUTH | WALL_EAST), (1, 0, WALL_WEST), (0, -1, WALL_NORTH)],
            (2, 3) => &[(0, 0, WALL_SOUTH | WALL_WEST), (0, -1, WALL_NORTH), (-1, 0, WALL_EAST)],
            _ => &[],
        };
        for &(dx, dz, mask) in parts {
            let mask = mask | if range { mask << PROJECTILE_SHIFT } else { 0 };
            self.change(x + dx, z + dz, level, mask, add);
        }
    }

    /// Whether something `size` tiles wide can take one step.
    #[allow(clippy::too_many_arguments)]
    pub fn can_travel(&self, level: i32, x: i32, z: i32, dx: i32, dz: i32, size: i32, extra: u32, terrain: Terrain) -> bool {
        if let Some(limits) = &self.limits
            && !limits.contains(&crate::coord::zone_index(x + dx, z + dz, 0))
        {
            return false;
        }
        self.can_step(level, x, z, dx, dz, size, extra, terrain)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn can_step(&self, level: i32, x: i32, z: i32, dx: i32, dz: i32, size: i32, extra: u32, terrain: Terrain) -> bool {
        let free = |x: i32, z: i32, block: u32| terrain.allows(self.get(x, z, level), block | extra);
        if size == 1 {
            let side = |dx: i32, dz: i32| match (dx, dz) {
                (0, -1) => BLOCK_SOUTH,
                (0, 1) => BLOCK_NORTH,
                (-1, 0) => BLOCK_WEST,
                (1, 0) => BLOCK_EAST,
                (-1, -1) => BLOCK_SOUTH_WEST,
                (-1, 1) => BLOCK_NORTH_WEST,
                (1, -1) => BLOCK_SOUTH_EAST,
                _ => BLOCK_NORTH_EAST,
            };
            return (dx != 0 || dz != 0)
                && free(x + dx, z + dz, side(dx, dz))
                && (dx == 0 || dz == 0 || free(x + dx, z, side(dx, 0)) && free(x, z + dz, side(0, dz)));
        }
        let last = size - 1;
        // The column or row that is stepped into.
        let ex = if dx < 0 { x - 1 } else { x + size };
        let ez = if dz < 0 { z - 1 } else { z + size };
        match (dx, dz) {
            (0, -1) => free(x, ez, BLOCK_SOUTH_WEST) && free(x + last, ez, BLOCK_SOUTH_EAST) && (1..last).all(|i| free(x + i, ez, BLOCK_NORTH_EAST_AND_WEST)),
            (0, 1) => free(x, ez, BLOCK_NORTH_WEST) && free(x + last, ez, BLOCK_NORTH_EAST) && (1..last).all(|i| free(x + i, ez, BLOCK_SOUTH_EAST_AND_WEST)),
            (-1, 0) => free(ex, z, BLOCK_SOUTH_WEST) && free(ex, z + last, BLOCK_NORTH_WEST) && (1..last).all(|i| free(ex, z + i, BLOCK_NORTH_AND_SOUTH_EAST)),
            (1, 0) => free(ex, z, BLOCK_SOUTH_EAST) && free(ex, z + last, BLOCK_NORTH_EAST) && (1..last).all(|i| free(ex, z + i, BLOCK_NORTH_AND_SOUTH_WEST)),
            (-1, -1) => free(ex, ez, BLOCK_SOUTH_WEST) && (0..last).all(|i| free(ex, z + i, BLOCK_NORTH_AND_SOUTH_EAST) && free(x + i, ez, BLOCK_NORTH_EAST_AND_WEST)),
            (-1, 1) => free(ex, ez, BLOCK_NORTH_WEST) && (0..last).all(|i| free(ex, z + i + 1, BLOCK_NORTH_AND_SOUTH_EAST) && free(x + i, ez, BLOCK_SOUTH_EAST_AND_WEST)),
            (1, -1) => free(ex, ez, BLOCK_SOUTH_EAST) && (0..last).all(|i| free(ex, z + i, BLOCK_NORTH_AND_SOUTH_WEST) && free(x + i + 1, ez, BLOCK_NORTH_EAST_AND_WEST)),
            (1, 1) => free(ex, ez, BLOCK_NORTH_EAST) && (0..last).all(|i| free(x + i + 1, ez, BLOCK_SOUTH_EAST_AND_WEST) && free(ex, z + i + 1, BLOCK_NORTH_AND_SOUTH_WEST)),
            _ => false,
        }
    }

    pub fn line_of_sight(&self, level: i32, from: Area, to: Area, extra: u32) -> bool {
        self.ray(level, from, to, extra, true)
    }

    pub fn line_of_walk(&self, level: i32, from: Area, to: Area) -> bool {
        self.ray(level, from, to, 0, false)
    }

    fn ray(&self, level: i32, from: Area, to: Area, extra: u32, sight: bool) -> bool {
        let pick = |a: i32, b: i32, size: i32| if a >= b { a } else { (a + size - 1).min(b) };
        let (sx, sz) = (pick(from.x, to.x, from.width), pick(from.z, to.z, from.length));
        let (ex, ez) = (pick(to.x, from.x, to.width), pick(to.z, from.z, to.length));
        if (sx, sz) == (ex, ez) {
            return true;
        }
        if sight && self.is_flagged(sx, sz, level, LOC | extra) {
            return false;
        }
        let side = |wall: u32| extra | if sight { LOC_PROJ_BLOCKER | wall << PROJECTILE_SHIFT } else { WALK_BLOCKED | wall };
        // The last tile may itself hold what is being looked at.
        let last = !(LOC_PROJ_BLOCKER | extra);
        let (dx, dz) = (ex - sx, ez - sz);
        let mut x_flags = side(if dx >= 0 { WALL_WEST } else { WALL_EAST });
        let mut z_flags = side(if dz >= 0 { WALL_SOUTH } else { WALL_NORTH });
        let half = 1 << 15;
        if dx.abs() > dz.abs() {
            let mut scaled = (sz << 16) + half - (dz < 0) as i32;
            let tangent = (dz << 16) / dx.abs();
            let mut x = sx;
            while x != ex {
                x += dx.signum();
                let z = scaled >> 16;
                if sight && (x, z) == (ex, ez) {
                    x_flags &= last;
                }
                if self.is_flagged(x, z, level, x_flags) {
                    return false;
                }
                scaled += tangent;
                let next = scaled >> 16;
                if sight && (x, next) == (ex, ez) {
                    z_flags &= last;
                }
                if next != z && self.is_flagged(x, next, level, z_flags) {
                    return false;
                }
            }
        } else {
            let mut scaled = (sx << 16) + half - (dx < 0) as i32;
            let tangent = (dx << 16) / dz.abs();
            let mut z = sz;
            while z != ez {
                z += dz.signum();
                let x = scaled >> 16;
                if sight && (x, z) == (ex, ez) {
                    z_flags &= last;
                }
                if self.is_flagged(x, z, level, z_flags) {
                    return false;
                }
                scaled += tangent;
                let next = scaled >> 16;
                if sight && (next, z) == (ex, ez) {
                    x_flags &= last;
                }
                if next != x && self.is_flagged(next, z, level, x_flags) {
                    return false;
                }
            }
        }
        true
    }

    /// Whether something at `x`, `z` is close enough to use what stands at `to`.
    pub fn reached(&self, level: i32, x: i32, z: i32, size: i32, to: Area, how: Approach) -> bool {
        if how.shape != SHAPE_ENTITY && x == to.x && z == to.z {
            return true;
        }
        match how.shape {
            SHAPE_ENTITY | 10 | 11 | 22 => {
                let turned = if how.angle & 1 == 1 { Area { width: to.length, length: to.width, ..to } } else { to };
                let sides = if how.angle == 0 { how.closed_sides } else { (how.closed_sides << how.angle) & 0xf | how.closed_sides >> (4 - how.angle) };
                if Area::new(x, z, size, size).intersects(&turned) { how.shape != SHAPE_ENTITY } else { self.beside(level, x, z, size, turned, sides) }
            }
            0..=9 => {
                if size != 1 && Area::new(x, z, size, size).intersects(&Area::tile(to.x, to.z)) {
                    return true;
                }
                self.reached_wall(level, x, z, size, to, how)
            }
            _ => false,
        }
    }

    /// Whether an area is touched from the side, without a wall in between.
    fn beside(&self, level: i32, x: i32, z: i32, size: i32, to: Area, closed: u32) -> bool {
        const NORTH: u32 = 1;
        const EAST: u32 = 2;
        const SOUTH: u32 = 4;
        const WEST: u32 = 8;
        let (east, north) = (to.x + to.width, to.z + to.length);
        if size == 1 {
            let clear = |wall: u32, side: u32| self.get(x, z, level) & wall == 0 && closed & side == 0;
            let (in_x, in_z) = (x >= to.x && x < east, z >= to.z && z < north);
            return x == to.x - 1 && in_z && clear(WALL_EAST, WEST)
                || x == east && in_z && clear(WALL_WEST, EAST)
                || z == to.z - 1 && in_x && clear(WALL_NORTH, SOUTH)
                || z == north && in_x && clear(WALL_SOUTH, NORTH);
        }
        let along_z = |at: i32, wall: u32| (z.max(to.z)..(z + size).min(north)).any(|side| self.get(at, side, level) & wall == 0);
        let along_x = |at: i32, wall: u32| (x.max(to.x)..(x + size).min(east)).any(|side| self.get(side, at, level) & wall == 0);
        if east == x && closed & EAST == 0 {
            along_z(east - 1, WALL_EAST)
        } else if x + size == to.x && closed & WEST == 0 {
            along_z(to.x, WALL_WEST)
        } else if z == north && closed & NORTH == 0 {
            along_x(north - 1, WALL_NORTH)
        } else if to.z == z + size && closed & SOUTH == 0 {
            along_x(to.z, WALL_SOUTH)
        } else {
            false
        }
    }

    fn reached_wall(&self, level: i32, x: i32, z: i32, size: i32, to: Area, how: Approach) -> bool {
        let here = self.get(x, z, level);
        let (over_x, over_z) = (to.x >= x && to.x < x + size, to.z >= z && to.z < z + size);
        let west = x == to.x - size && over_z;
        let east = x == to.x + 1 && over_z;
        let north = z == to.z + 1 && over_x;
        let south = z == to.z - size && over_x;
        let clear = |mask: u32| here & mask == 0;
        match (how.shape, how.angle) {
            (0, 0) => west || north && clear(BLOCK_NORTH) || south && clear(BLOCK_SOUTH),
            (0, 1) => north || west && clear(BLOCK_WEST) || east && clear(BLOCK_EAST),
            (0, 2) => east || north && clear(BLOCK_NORTH) || south && clear(BLOCK_SOUTH),
            (0, _) => south || west && clear(BLOCK_WEST) || east && clear(BLOCK_EAST),
            (2, 0) => west || north || east && clear(BLOCK_EAST) || south && clear(BLOCK_SOUTH),
            (2, 1) => north || east || west && clear(BLOCK_WEST) || south && clear(BLOCK_SOUTH),
            (2, 2) => east || south || west && clear(BLOCK_WEST) || north && clear(BLOCK_NORTH),
            (2, _) => west || south || north && clear(BLOCK_NORTH) || east && clear(BLOCK_EAST),
            // A larger creature is held to stricter flags here than a small one.
            (9, _) if size != 1 => north && clear(BLOCK_NORTH) || south && clear(BLOCK_SOUTH) || west && clear(BLOCK_WEST) || east && clear(BLOCK_EAST),
            (8 | 9, _) => north && clear(WALL_SOUTH) || south && clear(WALL_NORTH) || west && clear(WALL_EAST) || east && clear(WALL_WEST),
            (6 | 7, angle) => match if how.shape == 7 { (angle + 2) & 3 } else { angle } {
                0 => east && clear(WALL_WEST) || south && clear(WALL_NORTH),
                1 => west && clear(WALL_EAST) || south && clear(WALL_NORTH),
                2 => west && clear(WALL_EAST) || north && clear(WALL_SOUTH),
                _ => east && clear(WALL_WEST) || north && clear(WALL_SOUTH),
            },
            _ => false,
        }
    }

    /// The corners of the shortest way there, or to the nearest point that can be reached.
    pub fn find_path(&mut self, level: i32, sx: i32, sz: i32, size: i32, to: Area, how: Approach) -> Vec<(i32, i32)> {
        const NORTH: u8 = 1;
        const EAST: u8 = 2;
        const SOUTH: u8 = 4;
        const WEST: u8 = 8;
        // The order decides between routes of the same length. Each step remembers the way back.
        const STEPS: [(i32, i32, u8); 8] = [
            (-1, 0, EAST),
            (1, 0, WEST),
            (0, -1, NORTH),
            (0, 1, SOUTH),
            (-1, -1, NORTH | EAST),
            (1, -1, NORTH | WEST),
            (-1, 1, SOUTH | EAST),
            (1, 1, SOUTH | WEST),
        ];
        let cell = |x: i32, z: i32| (x * SEARCH + z) as usize;
        self.directions.fill(0);
        self.distances.fill(FAR);
        let (base_x, base_z) = (sx - SEARCH / 2, sz - SEARCH / 2);
        let start = (SEARCH / 2, SEARCH / 2);
        self.directions[cell(start.0, start.1)] = 99;
        self.distances[cell(start.0, start.1)] = 0;
        self.ring[0] = start;
        let (mut read, mut write) = (0, 1);
        let limit = SEARCH - size;
        let mut found = None;
        while read != write {
            let (x, z) = self.ring[read];
            read = (read + 1) % RING;
            if self.reached(level, base_x + x, base_z + z, size, to, how) {
                found = Some((x, z));
                break;
            }
            let distance = self.distances[cell(x, z)] + 1;
            for (dx, dz, back) in STEPS {
                let inside = |at: i32, step: i32| step == 0 || if step < 0 { at > 0 } else { at < limit };
                if !inside(x, dx) || !inside(z, dz) {
                    continue;
                }
                let at = cell(x + dx, z + dz);
                if self.directions[at] == 0 && self.can_step(level, base_x + x, base_z + z, dx, dz, size, 0, Terrain::Normal) {
                    self.directions[at] = back;
                    self.distances[at] = distance;
                    self.ring[write] = (x + dx, z + dz);
                    write = (write + 1) % RING;
                }
            }
        }
        let turned = if how.angle & 1 == 1 { Area { width: to.length, length: to.width, ..to } } else { to };
        let Some((mut x, mut z)) = found.or_else(|| self.nearest(to.x - base_x, to.z - base_z, turned.width, turned.length)) else {
            return Vec::new();
        };
        let mut corners = Vec::new();
        let mut current = 0;
        while (x, z) != start {
            let next = self.directions[cell(x, z)];
            if next != current {
                current = next;
                corners.push((base_x + x, base_z + z));
            }
            x += (current & EAST != 0) as i32 - (current & WEST != 0) as i32;
            z += (current & NORTH != 0) as i32 - (current & SOUTH != 0) as i32;
        }
        corners.reverse();
        corners.truncate(25);
        corners
    }

    fn nearest(&self, to_x: i32, to_z: i32, width: i32, length: i32) -> Option<(i32, i32)> {
        let (mut best, mut cost, mut steps) = (None, 1000, 100);
        for x in (to_x - 10).max(0)..=(to_x + 10).min(SEARCH - 1) {
            for z in (to_z - 10).max(0)..=(to_z + 10).min(SEARCH - 1) {
                let distance = self.distances[(x * SEARCH + z) as usize];
                if distance >= 100 {
                    continue;
                }
                let off = |at: i32, to: i32, size: i32| (to - at).max(at - (to + size - 1)).max(0);
                let (dx, dz) = (off(x, to_x, width), off(z, to_z, length));
                let c = dx * dx + dz * dz;
                if c < cost || c == cost && steps > distance {
                    (best, cost, steps) = (Some((x, z)), c, distance);
                }
            }
        }
        best
    }

    /// The straight way creatures walk: diagonally first, giving up at the first obstacle.
    pub fn find_naive_path(&self, level: i32, from: Area, to: Area, extra: u32, terrain: Terrain) -> Option<(i32, i32)> {
        if from.intersects(&to) {
            let (dx, dz) = [(-1, 0), (1, 0), (0, 1), (0, -1)][fastrand::usize(..4)];
            return Some((from.x + dx, from.z + dz));
        }
        let (mut x, mut z) = naive_target(from, to.x, to.z)?;
        let at = Area { x, z, ..from };
        let corner = (x + from.width == to.x || x == to.x + to.width) && (z + from.length == to.z || z == to.z + to.length);
        if corner || at.intersects(&to) {
            return Some((x, z));
        }
        while x != to.x && z != to.z {
            let (dx, dz) = ((to.x - x).signum(), (to.z - z).signum());
            if self.can_travel(level, x, z, dx, dz, from.width, extra, terrain) {
                x += dx;
                z += dz;
            } else if self.can_travel(level, x, z, dx, 0, from.width, extra, terrain) {
                x += dx;
            } else if self.can_travel(level, x, z, 0, dz, from.width, extra, terrain) {
                z += dz;
            } else {
                break;
            }
        }
        Some((x, z))
    }
}

/// The side of a tile that something walks up to.
fn naive_target(from: Area, tx: i32, tz: i32) -> Option<(i32, i32)> {
    let (width, length) = (from.width, from.length);
    let diagonal = from.x - tx + (from.z - tz);
    let anti = from.x - tx - (from.z - tz);
    let south_west = anti < 0;
    let north_west = diagonal >= -(width - 1);
    let north_east = anti > width - length;
    let south_east = diagonal <= -(length - 1);
    if south_west && !north_west {
        let off = if diagonal >= -width {
            (diagonal + width).min(0)
        } else if anti > -width {
            -(width + anti)
        } else {
            0
        };
        Some((tx - width, tz + off))
    } else if north_west && !north_east {
        let off = if anti >= -1 {
            (anti + 1).min(0)
        } else if diagonal < 1 {
            (diagonal - 1).max(-(width - 1))
        } else {
            0
        };
        Some((tx + off, tz + 1))
    } else if north_east && !south_east {
        let off = if anti <= 1 {
            1 - anti
        } else if diagonal < 1 {
            (diagonal - 1).max(-(length - 1))
        } else {
            0
        };
        Some((tx + 1, tz + off))
    } else if south_east && !south_west {
        let off = if diagonal > -length {
            (diagonal + length).min(0)
        } else if anti < length {
            (anti - length).max(-(length - 1))
        } else {
            0
        };
        Some((tx + off, tz - length))
    } else {
        None
    }
}
