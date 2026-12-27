//! The ground of a build area, as stored in map files.

use crate::tables::cos;
use lc_cache::{Loc, MapSource, SIZE};
use lc_io::Reader;

pub(crate) const LEVELS: usize = 4;
/// Corner arrays have one more row and column than there are tiles.
const STRIDE: usize = SIZE + 1;

/// Tile flags.
const LINK_BELOW: u8 = 2;
pub(crate) const VISIBLE_BELOW: u8 = 8;
pub(crate) const HIGH_DETAIL_ONLY: u8 = 16;

/// One value per level and tile (or tile corner), indexed `[level][x][z]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid<T>(Vec<T>);

impl<T: Copy> Grid<T> {
    pub(crate) const LEN: usize = LEVELS * STRIDE * STRIDE;

    pub(crate) fn new(fill: T) -> Self {
        Grid(vec![fill; Self::LEN])
    }

    #[inline(always)]
    pub(crate) fn index(level: usize, x: i32, z: i32) -> usize {
        debug_assert!((0..STRIDE as i32).contains(&x) && (0..STRIDE as i32).contains(&z));
        (level * STRIDE + x as usize) * STRIDE + z as usize
    }

    #[inline(always)]
    pub fn get(&self, level: usize, x: i32, z: i32) -> T {
        self.0[Self::index(level, x, z)]
    }

    #[inline(always)]
    pub fn at(&mut self, level: usize, x: i32, z: i32) -> &mut T {
        &mut self.0[Self::index(level, x, z)]
    }
}

/// The lie of the land: what is still needed once a scene is built.
#[derive(Debug, Clone)]
pub struct Relief {
    /// Heights of the south-west corners of tiles. Up is negative.
    pub heights: Grid<i32>,
    pub flags: Grid<u8>,
}

/// Everything about the ground of a build area. Fill it from map files with [`Terrain::load`], or
/// set the fields directly. Tiles without a floor have a 0 there.
#[derive(Debug, Clone)]
pub struct Terrain {
    pub relief: Relief,
    /// Floor id + 1 of the blended ground colour.
    pub underlay: Grid<u8>,
    /// Floor id + 1 of what lies on top, and how that covers the tile.
    pub overlay: Grid<u8>,
    pub shape: Grid<u8>,
    pub rotation: Grid<u8>,
    /// Darkness at tile corners.
    pub(crate) shadow: Grid<u8>,
}

impl Default for Terrain {
    fn default() -> Self {
        let bytes = || Grid::new(0);
        Terrain {
            relief: Relief { heights: Grid::new(0), flags: bytes() },
            underlay: bytes(),
            overlay: bytes(),
            shape: bytes(),
            rotation: bytes(),
            shadow: bytes(),
        }
    }
}

pub(crate) fn is_tile(x: i32, z: i32) -> bool {
    (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&z)
}

impl Terrain {
    /// Reads the ground of all map squares around a build area whose south-west tile is `base`.
    pub fn load(base: (i32, i32), sources: &[MapSource]) -> Self {
        let mut terrain = Terrain::default();
        let offset = |s: &MapSource| (s.x * 64 - base.0, s.z * 64 - base.1);
        for source in sources {
            if let Some(land) = &source.land {
                terrain.load_square(land, base, offset(source));
            }
        }
        // Squares that don't exist, except under ground, where nothing is expected to exist.
        for source in sources.iter().filter(|s| s.land.is_none() && base.1 / 8 + 6 < 800) {
            terrain.fade_square(offset(source));
        }
        terrain
    }

    /// Reads one map square of 64 by 64 tiles, whose south-west tile lands on `offset`.
    pub fn load_square(&mut self, data: &[u8], base: (i32, i32), offset: (i32, i32)) {
        let mut r = Reader::new(data);
        // Tiles outside the area still have to be read.
        let mut ignored = 0;
        for i in 0..LEVELS as i32 * 64 * 64 {
            let (level, x, z) = ((i >> 12) as usize, offset.0 + (i >> 6 & 63), offset.1 + (i & 63));
            let inside = is_tile(x, z);
            if inside {
                *self.relief.flags.at(level, x, z) = 0;
            }
            let rise = loop {
                match r.g1() {
                    0 if level == 0 => break noise(x + base.0 + 932_731, z + base.1 + 556_238),
                    0 => break 30,
                    1 => {
                        let height = r.g1();
                        break if height == 1 { 0 } else { height };
                    }
                    code @ 2..=49 => {
                        let id = r.g1() as u8;
                        if inside {
                            *self.overlay.at(level, x, z) = id;
                            *self.shape.at(level, x, z) = ((code - 2) / 4) as u8;
                            *self.rotation.at(level, x, z) = ((code - 2) & 3) as u8;
                        }
                    }
                    code @ 50..=81 => *(if inside { self.relief.flags.at(level, x, z) } else { &mut ignored }) = (code - 49) as u8,
                    code => *(if inside { self.underlay.at(level, x, z) } else { &mut ignored }) = (code - 81) as u8,
                }
            };
            if inside {
                let under = if level == 0 { 0 } else { self.relief.heights.get(level - 1, x, z) };
                *self.relief.heights.at(level, x, z) = under - rise * 8;
            }
        }
    }

    /// Darkens a map square that does not exist and joins its edges to the neighbours.
    pub fn fade_square(&mut self, (x0, z0): (i32, i32)) {
        let last = SIZE as i32 - 1;
        for z in z0..=z0 + 64 {
            for x in x0..=x0 + 64 {
                if !is_tile(x, z) {
                    continue;
                }
                *self.shadow.at(0, x, z) = 127;
                for (edge, from) in [
                    (x == x0 && x > 0, (x - 1, z)),
                    (x == x0 + 64 && x < last, (x + 1, z)),
                    (z == z0 && z > 0, (x, z - 1)),
                    (z == z0 + 64 && z < last, (x, z + 1)),
                ] {
                    if edge {
                        *self.relief.heights.at(0, x, z) = self.relief.heights.get(0, from.0, from.1);
                    }
                }
            }
        }
    }
}

impl Relief {
    /// The ground height at a point in 128ths of a tile, for someone walking on `level`.
    pub fn height_at(&self, x: i32, z: i32, level: u8) -> i32 {
        let (tx, tz) = (x >> 7, z >> 7);
        if !is_tile(tx, tz) || level as usize >= LEVELS {
            return 0;
        }
        let [sw, se, ne, nw] = self.corners(self.stored_level(level, tx, tz), tx, tz);
        let (fx, fz) = (x & 0x7f, z & 0x7f);
        let south = (sw * (128 - fx) + se * fx) >> 7;
        let north = (nw * (128 - fx) + ne * fx) >> 7;
        (south * (128 - fz) + north * fz) >> 7
    }

    /// Heights at the south-west, south-east, north-east and north-west of a tile.
    pub(crate) fn corners(&self, level: usize, x: i32, z: i32) -> [i32; 4] {
        [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(dx, dz)| self.heights.get(level, x + dx, z + dz))
    }

    /// Whether a column of tiles is stored one level too high, because of a bridge at ground level.
    pub(crate) fn is_bridge(&self, x: i32, z: i32) -> bool {
        self.flags.get(1, x, z) & LINK_BELOW != 0
    }

    /// The level that map files store for what people on `level` see around them.
    pub(crate) fn stored_level(&self, level: u8, x: i32, z: i32) -> usize {
        level as usize + (level < 3 && self.is_bridge(x, z)) as usize
    }

    /// The level from which a tile starts to be drawn.
    pub(crate) fn drawn_from(&self, level: usize, x: i32, z: i32) -> u8 {
        if self.flags.get(level, x, z) & VISIBLE_BELOW != 0 {
            0
        } else {
            level as u8 - (level > 0 && self.is_bridge(x, z)) as u8
        }
    }

    /// Whether a low-detail scene for `only` leaves this tile out.
    pub(crate) fn skipped(&self, only: Option<u8>, level: usize, x: i32, z: i32) -> bool {
        only.is_some_and(|only| self.flags.get(level, x, z) & HIGH_DETAIL_ONLY != 0 || self.drawn_from(level, x, z) != only)
    }
}

/// Reads the locs of one map square, whose south-west tile lands on `offset` in the build area.
/// Levels are as stored: tiles at bridges are one too high. The outermost tiles have no locs.
pub fn read_locs(data: &[u8], offset: (i32, i32), out: &mut Vec<Loc>) {
    let mut r = Reader::new(data);
    let mut id = -1;
    loop {
        match r.gsmarts() {
            0 => return,
            delta => id += delta,
        }
        let mut pos = 0;
        loop {
            match r.gsmarts() {
                0 => break,
                delta => pos += delta - 1,
            }
            let info = r.g1();
            let (x, z) = (offset.0 + (pos >> 6 & 63), offset.1 + (pos & 63));
            let last = SIZE as i32 - 1;
            if x > 0 && z > 0 && x < last && z < last && pos >> 12 < LEVELS as i32 {
                out.push(Loc { id: id as u16, level: (pos >> 12) as u8, x: x as u8, z: z as u8, shape: (info >> 2) as u8, angle: (info & 3) as u8 });
            }
        }
    }
}

/// Natural ground height in steps of 8, where the map gives none.
fn noise(x: i32, z: i32) -> i32 {
    let sum = smooth(x + 45365, z + 91923, 4) + ((smooth(x + 10294, z + 37821, 2) - 128) >> 1) + ((smooth(x, z, 1) - 128) >> 2) - 128;
    ((sum as f64 * 0.3) as i32 + 35).clamp(10, 60)
}

/// Noise at a coarser scale, interpolated between its points.
fn smooth(x: i32, z: i32, scale: i32) -> i32 {
    let (ix, iz) = (x / scale, z / scale);
    let mix = |a: i32, b: i32, part: i32| {
        let f = (65536 - cos(part * 1024 / scale)) >> 1;
        ((a * (65536 - f)) >> 16) + ((b * f) >> 16)
    };
    let row = |iz: i32| mix(blurred(ix, iz), blurred(ix + 1, iz), x & (scale - 1));
    mix(row(iz), row(iz + 1), z & (scale - 1))
}

fn blurred(x: i32, z: i32) -> i32 {
    let sum = |at: [(i32, i32); 4]| -> i32 { at.iter().map(|(dx, dz)| random(x + dx, z + dz)).sum() };
    sum([(-1, -1), (1, -1), (-1, 1), (1, 1)]) / 16 + sum([(-1, 0), (1, 0), (0, -1), (0, 1)]) / 8 + random(x, z) / 4
}

fn random(x: i32, z: i32) -> i32 {
    let n = x + z * 57;
    let n = n << 13 ^ n;
    let n = n.wrapping_mul(n.wrapping_mul(n).wrapping_mul(15731).wrapping_add(789_221)).wrapping_add(1_376_312_589);
    (n & 0x7fff_ffff) >> 19 & 0xff
}
