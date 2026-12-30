//! Places on the map, and how they are packed into one number.

/// A tile. Packed as `level << 28 | x << 14 | z`, the way scripts and saves see it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Coord {
    pub level: i32,
    pub x: i32,
    pub z: i32,
}

impl Coord {
    pub fn new(level: i32, x: i32, z: i32) -> Self {
        Coord { level, x, z }
    }
    pub fn unpack(packed: i32) -> Self {
        Coord { level: packed >> 28 & 3, x: packed >> 14 & 0x3fff, z: packed & 0x3fff }
    }
    pub fn pack(self) -> i32 {
        pack(self.level, self.x, self.z)
    }
    pub fn zone(self) -> u32 {
        zone_index(self.x, self.z, self.level)
    }
    pub fn distance(self, x: i32, z: i32) -> i32 {
        distance(self.x, self.z, x, z)
    }
}

impl std::fmt::Display for Coord {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}_{}_{}_{}_{}", self.level, self.x >> 6, self.z >> 6, self.x & 63, self.z & 63)
    }
}

pub fn pack(level: i32, x: i32, z: i32) -> i32 {
    z & 0x3fff | (x & 0x3fff) << 14 | (level & 3) << 28
}

/// The number of the zone (eight by eight tiles) that holds a tile.
pub fn zone_index(x: i32, z: i32, level: i32) -> u32 {
    ((x >> 3) & 0x7ff | ((z >> 3) & 0x7ff) << 11 | (level & 3) << 22) as u32
}

/// The south-west tile of a zone.
pub fn zone_corner(index: u32) -> Coord {
    let i = index as i32;
    Coord { level: i >> 22, x: (i & 0x7ff) << 3, z: (i >> 11 & 0x7ff) << 3 }
}

/// A tile inside its zone, as zone packets name it.
pub fn in_zone(x: i32, z: i32) -> i32 {
    (x & 7) << 4 | z & 7
}

pub fn distance(ax: i32, az: i32, bx: i32, bz: i32) -> i32 {
    (ax - bx).abs().max((az - bz).abs())
}

/// Directions as the update packets number them, or -1 for staying put.
pub fn direction(sx: i32, sz: i32, tx: i32, tz: i32) -> i32 {
    match ((tx - sx).signum(), (tz - sz).signum()) {
        (-1, 1) => 0,
        (0, 1) => 1,
        (1, 1) => 2,
        (-1, 0) => 3,
        (1, 0) => 4,
        (-1, -1) => 5,
        (0, -1) => 6,
        (1, -1) => 7,
        _ => -1,
    }
}

pub fn delta(direction: i32) -> (i32, i32) {
    match direction {
        0 => (-1, 1),
        1 => (0, 1),
        2 => (1, 1),
        3 => (-1, 0),
        4 => (1, 0),
        5 => (-1, -1),
        6 => (0, -1),
        7 => (1, -1),
        _ => (0, 0),
    }
}

/// The middle of something `size` tiles wide, in half tiles.
pub fn fine(at: i32, size: i32) -> i32 {
    at * 2 + size
}
