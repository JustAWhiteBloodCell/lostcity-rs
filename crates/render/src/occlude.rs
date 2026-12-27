//! Finding out what cannot be seen: tiles outside the view, and things behind walls and floors.

use crate::tables::{Turn, sin};
use crate::terrain::Grid;
use std::sync::{Arc, LazyLock};

/// Tiles are drawn up to this far from the camera.
pub(crate) const REACH: i32 = 25;
const SPAN: usize = REACH as usize * 2 + 1;

/// A bit per tile around the camera: `[dx + REACH]`, then bit `dz + REACH`.
pub(crate) type View = [u64; SPAN];

/// Which tiles can be in view, by the pitch and yaw of the camera. Depends only on the size of the
/// canvas, so views can share one.
pub struct Visibility(Vec<View>);

impl Visibility {
    const YAWS: usize = 32;

    pub fn new(width: i32, height: i32) -> Arc<Self> {
        // First the tile corners in view for certain directions.
        const WIDE: usize = SPAN + 2;
        let mut corners = vec![[0u64; WIDE]; 9 * Self::YAWS];
        for (i, seen) in corners.iter_mut().enumerate() {
            let pitch = (i / Self::YAWS) as i32 * 32 + 128;
            let (tilt, turn) = (Turn::new(pitch), Turn::new((i % Self::YAWS) as i32 * 64));
            // The usual height of the camera at this pitch.
            let above = (((pitch + 15) * 3 + 600) * sin(pitch + 15)) >> 16;
            for (dx, row) in (-REACH - 1..).zip(seen) {
                for dz in 0..WIDE as i32 {
                    let (x, far) = turn.apply(dx * 128, (dz - REACH - 1) * 128);
                    let visible = (-500..=800).step_by(128).any(|y| {
                        let (z, y) = tilt.apply(far, above + y);
                        (50..=3500).contains(&z)
                            && (0..=width).contains(&(width / 2 + (x << 9) / z))
                            && (0..=height).contains(&(height / 2 + (y << 9) / z))
                    });
                    *row |= (visible as u64) << dz;
                }
            }
        }
        // Then the tiles near any of those for the directions on either side.
        let views = (0..8 * Self::YAWS).map(|i| {
            let (pitch, yaw) = (i / Self::YAWS, i % Self::YAWS);
            let around = [pitch, pitch + 1].map(|p| [yaw, (yaw + 1) % 31].map(|y| &corners[p * Self::YAWS + y]));
            let mut view = [0; SPAN];
            for (x, row) in view.iter_mut().enumerate().take(SPAN - 1) {
                let near = around.iter().flatten().flat_map(|c| &c[x..x + 3]).fold(0, |all, c| all | c);
                *row = (near | near >> 1 | near >> 2) & ((1 << (SPAN - 1)) - 1);
            }
            view
        });
        Arc::new(Visibility(views.collect()))
    }

    /// For the canvas of the original client.
    pub(crate) fn standard() -> Arc<Self> {
        static STANDARD: LazyLock<Arc<Visibility>> = LazyLock::new(|| Visibility::new(512, 334));
        STANDARD.clone()
    }

    pub(crate) fn view(&self, pitch: i32, yaw: i32) -> &View {
        &self.0[(pitch - 128) as usize / 32 * Self::YAWS + (yaw & 0x7ff) as usize / 64]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plane {
    /// A wall along z, at one x.
    X,
    /// A wall along x, at one z.
    Z,
    /// A floor.
    Y,
}

/// A large flat surface that hides what is behind it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Occluder {
    pub plane: Plane,
    pub min: [i32; 3],
    pub max: [i32; 3],
}

/// An occluder as seen from the camera: its two extents widen with the distance behind it.
struct Shade {
    axis: usize,
    /// Whether what it hides is on the side of larger coordinates.
    beyond: bool,
    at: i32,
    /// For the two other axes: which, the range at the plane, and how it grows, in 256ths.
    sides: [(usize, [i32; 2], [i32; 2]); 2],
}

impl Shade {
    #[inline]
    fn covers(&self, point: [i32; 3]) -> bool {
        let depth = if self.beyond { point[self.axis] - self.at } else { self.at - point[self.axis] };
        depth > 0
            && self.sides.iter().all(|&(axis, [min, max], [grow_min, grow_max])| {
                let v = point[axis];
                v >= min + ((grow_min * depth) >> 8) && v <= max + ((grow_max * depth) >> 8)
            })
    }
}

/// What hides things in the current frame.
#[derive(Default)]
pub(crate) struct Occlusion {
    shades: Vec<Shade>,
    /// Per tile: 0 if not known yet, 1 if its ground is hidden, 2 if not.
    ground: Vec<u8>,
}

const HIDDEN: u8 = 1;
const SEEN: u8 = 2;

impl Occlusion {
    /// Picks the occluders that matter from here.
    pub fn begin(&mut self, occluders: &[Occluder], camera: [i32; 3], view: &View) {
        self.ground.clear();
        self.ground.resize(Grid::<u8>::LEN, 0);
        self.shades.clear();
        for o in occluders {
            let tiles = |axis: usize| {
                let of = |v: i32| v / 128 + REACH - camera[axis] / 128;
                (of(o.min[axis]), of(o.max[axis]))
            };
            // The tiles along it, as far as they are within reach.
            let ((x0, x1), (z0, z1)) = (tiles(0), tiles(2));
            let (last, all) = (REACH * 2, |a: i32, b: i32| (a.max(0), b.min(REACH * 2)));
            let ((x0, x1), (z0, z1)) = match o.plane {
                Plane::X if (0..=last).contains(&x0) => ((x0, x0), all(z0, z1)),
                Plane::Z if (0..=last).contains(&z0) => (all(x0, x1), (z0, z0)),
                Plane::Y => (all(x0, x1), all(z0, z1)),
                _ => continue,
            };
            if x0 > x1 || z0 > z1 {
                continue;
            }
            let row = u64::MAX >> (63 - (z1 - z0)) << z0;
            if view[x0 as usize..=x1 as usize].iter().all(|r| r & row == 0) {
                continue;
            }

            let (axis, others) = match o.plane {
                Plane::X => (0, [2, 1]),
                Plane::Z => (2, [0, 1]),
                Plane::Y => (1, [0, 2]),
            };
            let distance = o.min[axis] - camera[axis];
            // Too close to tell which side of it things are on. Floors only hide what is below.
            if if axis == 1 { distance <= 128 } else { distance.abs() <= 32 } {
                continue;
            }
            let sides = others.map(|axis| {
                let grow = |edge: i32| ((edge - camera[axis]) << 8) / distance.abs();
                (axis, [o.min[axis], o.max[axis]], [grow(o.min[axis]), grow(o.max[axis])])
            });
            self.shades.push(Shade { axis, beyond: distance > 0, at: o.min[axis], sides });
        }
    }

    fn hidden(&self, point: [i32; 3]) -> bool {
        self.shades.iter().any(|s| s.covers(point))
    }

    pub fn ground_hidden(&mut self, heights: &Grid<i32>, level: usize, x: i32, z: i32) -> bool {
        let index = Grid::<u8>::index(level, x, z);
        if self.ground[index] == 0 {
            self.ground[index] = if self.corners_hidden(heights, level, x, z, 0) { HIDDEN } else { SEEN };
        }
        self.ground[index] == HIDDEN
    }

    /// Whether all points at some height above the corners of a tile are hidden.
    fn corners_hidden(&self, heights: &Grid<i32>, level: usize, x: i32, z: i32, above: i32) -> bool {
        [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().all(|(dx, dz)| {
            let inset = |tile: i32, far: i32| (tile << 7) + if far == 1 { 127 } else { 1 };
            self.hidden([inset(x, dx), heights.get(level, x + dx, z + dz) - above, inset(z, dz)])
        })
    }

    /// Whether something as high as `above` on one tile is hidden.
    pub fn tile_hidden(&mut self, heights: &Grid<i32>, level: usize, x: i32, z: i32, above: i32) -> bool {
        self.ground_hidden(heights, level, x, z) && self.corners_hidden(heights, level, x, z, above)
    }

    /// The same for something that may cover several tiles.
    pub fn sprite_hidden(&mut self, heights: &Grid<i32>, level: usize, min: (u8, u8), max: (u8, u8), above: i32) -> bool {
        let ((x0, z0), (x1, z1)) = ((min.0 as i32, min.1 as i32), (max.0 as i32, max.1 as i32));
        if min == max {
            return self.tile_hidden(heights, level, x0, z0, above);
        }
        if (x0..=x1).any(|x| (z0..=z1).any(|z| self.ground[Grid::<u8>::index(level, x, z)] == SEEN)) {
            return false;
        }
        let y = heights.get(level, x0, z0) - above;
        let (x, z) = ([(x0 << 7) + 1, (x1 << 7) - 1], [(z0 << 7) + 2, (z1 << 7) - 1]);
        x.into_iter().all(|x| z.into_iter().all(|z| self.hidden([x, y, z])))
    }

    /// Whether a wall at an edge (1, 2, 4, 8) or corner (16, 32, 64, 128) of a tile is hidden.
    pub fn wall_hidden(&mut self, heights: &Grid<i32>, camera: [i32; 3], level: usize, x: i32, z: i32, kind: u8) -> bool {
        if !self.ground_hidden(heights, level, x, z) {
            return false;
        }
        let (x, z, y) = (x << 7, z << 7, heights.get(level, x, z) - 1);
        // The ends of an edge, and whether the tile is between it and the camera.
        let (a, b, behind) = match kind {
            1 => ((x, z), (x, z + 128), x > camera[0]),
            2 => ((x, z + 128), (x + 128, z + 128), z < camera[2]),
            4 => ((x + 128, z), (x + 128, z + 128), x < camera[0]),
            8 => ((x, z), (x + 128, z), z > camera[2]),
            _ => {
                let corner = match kind {
                    16 => (x, z + 128),
                    32 => (x + 128, z + 128),
                    64 => (x + 128, z),
                    _ => (x, z),
                };
                return self.hidden([x + 64, y - 238, z + 64]) && self.hidden([corner.0, y - 230, corner.1]);
            }
        };
        let both = |y: i32| self.hidden([a.0, y, a.1]) && self.hidden([b.0, y, b.1]);
        (!behind || both(y)) && (level == 0 || both(y - 120)) && both(y - 230)
    }
}
