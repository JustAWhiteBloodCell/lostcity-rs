use crate::{CollisionMap, Ground, SIZE, Variants, config::LocType};
use lc_io::Reader;
use std::sync::Arc;

/// What part of a tile a loc occupies. A tile holds one of each, except several `Ground` locs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
    Wall = 0,
    WallDecor = 1,
    Ground = 2,
    GroundDecor = 3,
}

impl Layer {
    pub const ALL: [Layer; 4] = [Layer::Wall, Layer::WallDecor, Layer::Ground, Layer::GroundDecor];

    pub fn of_shape(shape: u8) -> Layer {
        match shape {
            0..=3 => Layer::Wall,
            4..=8 => Layer::WallDecor,
            22.. => Layer::GroundDecor,
            _ => Layer::Ground,
        }
    }
}

/// A placed object. Coordinates are relative to the build area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loc {
    pub id: u16,
    pub level: u8,
    pub x: u8,
    pub z: u8,
    pub shape: u8,
    pub angle: u8,
}

impl Loc {
    pub fn layer(&self) -> Layer {
        Layer::of_shape(self.shape)
    }

    fn tile(&self) -> u32 {
        tile_key(self.level, self.x, self.z)
    }

    /// Adds or removes what this loc blocks.
    pub fn apply(&self, kind: &LocType, map: &mut impl Ground, on: bool) {
        if !kind.blockwalk {
            return;
        }
        let (x, z) = (self.x as i32, self.z as i32);
        match self.shape {
            0..=3 => map.set_wall(x, z, self.shape, self.angle, kind.blockrange, on),
            4..=8 => {}
            22.. => {
                if kind.active {
                    map.set_ground(x, z, on);
                }
            }
            _ => map.set_loc(x, z, kind.width as i32, kind.length as i32, self.angle, kind.blockrange, on),
        }
    }
}

fn tile_key(level: u8, x: u8, z: u8) -> u32 {
    (level as u32) << 16 | (x as u32) << 8 | z as u32
}

/// Raw map data for one 64 by 64 square, kept for a renderer to build terrain from.
#[derive(Clone)]
pub struct MapSource {
    pub x: i32,
    pub z: i32,
    pub land: Option<Arc<[u8]>>,
    pub locs: Option<Arc<[u8]>>,
}

const BLOCK: u8 = 1;
const LINK_BELOW: u8 = 2;

/// The unchanging part of a build area: 104 by 104 tiles around a zone, on four levels.
/// Sessions in the same place share one, and copy only the levels that the server changes.
pub struct Scene {
    pub centre_zone: (i32, i32),
    /// World coordinates of tile (0, 0).
    pub base: (i32, i32),
    pub collision: [Arc<CollisionMap>; 4],
    pub sources: Vec<MapSource>,
    /// What the maps above became by changes.
    pub variants: Variants,
    /// Sorted by tile, in load order within one.
    locs: Vec<Loc>,
}

impl Scene {
    pub fn base_of(centre_zone: (i32, i32)) -> (i32, i32) {
        ((centre_zone.0 - 6) * 8, (centre_zone.1 - 6) * 8)
    }

    /// The map squares a build area needs. On Tutorial Island its surroundings are left out.
    pub fn squares((zx, zz): (i32, i32)) -> Vec<(i32, i32)> {
        let tutorial = matches!((zx / 8, zz / 8), (48 | 49, 48) | (48, 148));
        let mut out = Vec::with_capacity(9);
        for x in (zx - 6) / 8..=(zx + 6) / 8 {
            for z in (zz - 6) / 8..=(zz + 6) / 8 {
                if !(tutorial && (matches!(z, 49 | 149 | 147) || x == 50 || (x, z) == (49, 47))) {
                    out.push((x, z));
                }
            }
        }
        out
    }

    pub fn build(centre_zone: (i32, i32), sources: Vec<MapSource>, types: &[LocType]) -> Scene {
        let base = Self::base_of(centre_zone);
        let size = SIZE as i32;
        let mut flags = vec![0u8; 4 * SIZE * SIZE];
        let at = |level: usize, x: i32, z: i32| level * SIZE * SIZE + CollisionMap::index(x, z);

        for source in &sources {
            let Some(land) = &source.land else { continue };
            let mut r = Reader::new(land);
            for i in 0..4 * 64 * 64 {
                let (x, z) = (source.x * 64 - base.0 + (i >> 6 & 63), source.z * 64 - base.1 + (i & 63));
                let mut settings = 0;
                loop {
                    match r.g1() {
                        0 => break,
                        1 => {
                            r.g1();
                            break;
                        }
                        2..=49 => drop(r.g1()),
                        code @ 50..=81 => settings = (code - 49) as u8,
                        _ => {}
                    }
                }
                if (0..size).contains(&x) && (0..size).contains(&z) {
                    flags[at(i as usize >> 12, x, z)] = settings;
                }
            }
        }

        // Tiles under a bridge belong to the level below the one they are stored on.
        let lowered = |x: i32, z: i32| flags[at(1, x, z)] & LINK_BELOW != 0;
        let mut collision: [CollisionMap; 4] = Default::default();
        let mut locs = Vec::new();
        for source in &sources {
            let Some(data) = &source.locs else { continue };
            let mut r = Reader::new(data);
            let mut id = -1;
            loop {
                match r.gsmarts() {
                    0 => break,
                    delta => id += delta,
                }
                let mut pos = 0;
                loop {
                    match r.gsmarts() {
                        0 => break,
                        delta => pos += delta - 1,
                    }
                    let info = r.g1();
                    let (x, z) = (source.x * 64 - base.0 + (pos >> 6 & 63), source.z * 64 - base.1 + (pos & 63));
                    if x <= 0 || z <= 0 || x >= size - 1 || z >= size - 1 {
                        continue;
                    }
                    let level = (pos >> 12) - lowered(x, z) as i32;
                    let (Some(map), Some(kind)) = (collision.get_mut(level as usize), types.get(id as usize)) else { continue };
                    let loc = Loc { id: id as u16, level: level as u8, x: x as u8, z: z as u8, shape: (info >> 2) as u8, angle: (info & 3) as u8 };
                    loc.apply(kind, map, true);
                    if kind.is_visible(loc.shape) {
                        locs.push(loc);
                    }
                }
            }
        }
        locs.sort_by_key(Loc::tile);

        for level in 0..4 {
            for x in 0..size {
                for z in 0..size {
                    if flags[at(level, x, z)] & BLOCK != 0
                        && let Some(level) = level.checked_sub(lowered(x, z) as usize)
                    {
                        collision[level].set_ground(x, z, true);
                    }
                }
            }
        }
        Scene { centre_zone, base, collision: collision.map(CollisionMap::share), sources, variants: Variants::default(), locs }
    }

    pub fn locs(&self) -> &[Loc] {
        &self.locs
    }

    /// The locs whose south-west corner is on a tile.
    pub fn locs_at(&self, level: u8, x: u8, z: u8) -> &[Loc] {
        let key = tile_key(level, x, z);
        let start = self.locs.partition_point(|l| l.tile() < key);
        let len = self.locs[start..].iter().take_while(|l| l.tile() == key).count();
        &self.locs[start..start + len]
    }

    /// The loc on one layer of a tile. Later walls and decorations replace earlier ones, while the
    /// first of several ground locs is the one that counts.
    pub fn loc_at(&self, level: u8, x: u8, z: u8, layer: Layer) -> Option<Loc> {
        let mut here = self.locs_at(level, x, z).iter().filter(|l| l.layer() == layer);
        if layer == Layer::Ground { here.next().copied() } else { here.next_back().copied() }
    }
}
