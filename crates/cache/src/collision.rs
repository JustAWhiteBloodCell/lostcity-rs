//! Which tiles block movement and sight, for one level of a build area.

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

#[derive(Clone)]
pub struct CollisionMap {
    flags: [u32; SIZE * SIZE],
}

impl Default for CollisionMap {
    fn default() -> Self {
        let mut flags = [0; SIZE * SIZE];
        for i in 0..SIZE {
            for edge in [i, (SIZE - 1) * SIZE + i, i * SIZE, i * SIZE + SIZE - 1] {
                flags[edge] = BOUNDS;
            }
        }
        CollisionMap { flags }
    }
}

impl CollisionMap {
    pub const fn index(x: i32, z: i32) -> usize {
        x as usize * SIZE + z as usize
    }

    /// Raw flags, `BOUNDS` outside the area.
    #[inline]
    pub fn get(&self, x: i32, z: i32) -> u32 {
        if (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&z) { self.flags[Self::index(x, z)] } else { BOUNDS }
    }

    fn set(&mut self, x: i32, z: i32, flags: u32, on: bool) {
        if (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&z) {
            let f = &mut self.flags[Self::index(x, z)];
            *f = if on { *f | flags } else { *f & (BOUNDS & !flags) };
        }
    }

    pub fn set_ground(&mut self, x: i32, z: i32, on: bool) {
        self.set(x, z, GROUND, on);
    }

    /// Adds or removes a loc with the given unrotated size.
    #[expect(clippy::too_many_arguments)]
    pub fn set_loc(&mut self, x: i32, z: i32, width: i32, length: i32, angle: u8, blockrange: bool, on: bool) {
        let flags = SCENERY | if blockrange { SCENERY << SIGHT_SHIFT } else { 0 };
        let (width, length) = if angle & 1 == 1 { (length, width) } else { (width, length) };
        for tx in x..x + width {
            for tz in z..z + length {
                self.set(tx, tz, flags, on);
            }
        }
    }

    /// Adds or removes a wall of shape 0 (straight), 1 and 3 (corners) or 2 (L).
    pub fn set_wall(&mut self, x: i32, z: i32, shape: u8, angle: u8, blockrange: bool, on: bool) {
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
