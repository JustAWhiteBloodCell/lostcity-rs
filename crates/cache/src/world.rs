//! Ways across the whole world, doors included. One map serves every session, and nobody pays for it
//! until someone asks for a way.

use crate::{CollisionMap, FileIndex, Loc, MapSource, SIZE, Scene, Steps, config::LocType};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Width and length of a map square in tiles.
const SQUARE: usize = 64;
/// Tiles of a build area before the square in its middle.
const MARGIN: usize = 16;
const LEVELS: usize = 4;
/// Steps that opening a door takes the time of.
const DOOR: u32 = 4;
/// Directions clockwise from north-west, and the order to try them in: straight ones look better.
const OFFSETS: [(i32, i32); 8] = [(-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0)];
const ORDER: [usize; 8] = [0, 2, 4, 6, 1, 3, 5, 7];
/// Doors that only open from one side, and lead into a trap from the other.
const ONE_WAY: [(u8, i32, i32); 5] = [(0, 3108, 3353), (0, 3109, 3353), (0, 2924, 9654), (0, 2927, 9649), (0, 2931, 9640)];

/// Doors of the maze that a random event takes one to, by their id: those with `true` only let through
/// from the tile they are on, the others only onto it.
const MAZE_DOORS: [(u16, bool); 4] = [(3629, true), (3630, false), (3631, false), (3632, true)];
/// The walls of that maze offer to be opened too, but never do.
const MAZE_WALL: u16 = 3626;

/// A tile of the world: level, x and z.
pub type Tile = (u8, i32, i32);

type Bits = [[u64; SQUARE]; 8];

struct Square {
    /// Which steps can be taken once doors are open, by direction and column.
    open: Arc<Bits>,
    /// The same with doors closed, where there are any.
    shut: Option<Box<Bits>>,
    /// Tiles with the same number, which is never 0, are connected. Just one if all are the same.
    region: Box<[u32]>,
}

/// A way from one tile to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Every tile, with the one it starts from.
    pub tiles: Vec<(u16, u16)>,
    /// Whether it gets there, and not just near.
    pub complete: bool,
}

pub struct WorldMap {
    /// Place of a square in the list, plus one, by level, x and z.
    index: Box<[u16]>,
    squares: Vec<Square>,
    doors: HashSet<Tile>,
}

/// Whether a loc is a door or gate that players can open.
pub fn is_door(kind: &LocType, shape: u8) -> bool {
    matches!(shape, 0..=3 | 9) && kind.blockwalk && kind.op.iter().flatten().any(|o| o.eq_ignore_ascii_case("open"))
}

/// Whether a loc is one, going by its id too.
pub fn opens(id: u16, kind: &LocType, shape: u8) -> bool {
    id != MAZE_WALL && is_door(kind, shape)
}

/// Where a straight wall is: between its tile and the one in this direction.
pub fn beyond_wall(angle: u8) -> (i32, i32) {
    [(-1, 0), (0, 1), (1, 0), (0, -1)][angle as usize & 3]
}

/// Cuts a square out of the middle of a build area.
fn cut(steps: &Steps) -> Bits {
    std::array::from_fn(|dir| std::array::from_fn(|x| (steps.column(dir, x + MARGIN) >> MARGIN) as u64))
}

/// Cost of each tile of a square and the direction it was reached by. Costs are one too high, so that 0
/// means unseen.
type Page = Box<[(u32, u8)]>;

struct Search {
    /// By square.
    seen: Vec<Option<Page>>,
    used: Vec<usize>,
    /// Tiles to go on from, by cost and distance left, which only ever goes up a little.
    queue: [Vec<(u16, u16, u32)>; 16],
}

thread_local! {
    static SEARCH: RefCell<Search> = RefCell::new(Search { seen: Vec::new(), used: Vec::new(), queue: Default::default() });
}

impl WorldMap {
    /// Builds everything, which takes a moment. `files` gives inflated map files.
    pub fn build(index: &FileIndex, files: &HashMap<u16, Arc<[u8]>>, types: &[LocType]) -> Self {
        let mut world = WorldMap { index: vec![0; LEVELS << 16].into(), squares: Vec::new(), doors: HashSet::new() };
        let (mut empty, mut one_way) = (Vec::new(), Vec::new());
        for &(id, _) in index.map_squares() {
            let (x, z) = ((id >> 8) as i32, (id & 0xff) as i32);
            let centre = (x * 8 + 4, z * 8 + 4);
            let sources = Scene::squares(centre).into_iter().filter_map(|(x, z)| {
                let square = index.map_square(x, z)?;
                Some(MapSource { x, z, land: files.get(&square.land).cloned(), locs: files.get(&square.locs).cloned() })
            });
            let scene = Scene::build(centre, sources.collect(), types);
            world.add(&scene, (x, z), types, &mut empty);
            let inside = |v: u8| (MARGIN..MARGIN + SQUARE).contains(&(v as usize));
            for l in scene.locs().iter().filter(|l| inside(l.x) && inside(l.z)) {
                if let Some((_, out)) = MAZE_DOORS.iter().find(|(id, _)| *id == l.id) {
                    let (tile, (dx, dz)) = ((l.level, scene.base.0 + l.x as i32, scene.base.1 + l.z as i32), beyond_wall(l.angle));
                    let other = (tile.0, tile.1 + dx, tile.2 + dz);
                    one_way.push(if *out { (other, tile) } else { (tile, other) });
                }
            }
        }
        world.connect();
        // After connecting: a region may be left and entered by different doors.
        for (from, to) in one_way {
            world.forbid(from, to);
        }
        world
    }

    fn add(&mut self, scene: &Scene, (x, z): (i32, i32), types: &[LocType], empty: &mut Vec<Arc<Bits>>) {
        let kind = |l: &Loc| types.get(l.id as usize).filter(|k| opens(l.id, k, l.shape));
        let place = |l: &Loc| (l.level, scene.base.0 + l.x as i32, scene.base.1 + l.z as i32);
        for (level, map) in scene.collision.iter().enumerate() {
            let doors: Vec<_> = scene.locs().iter().filter(|l| l.level as usize == level && !ONE_WAY.contains(&place(l))).filter_map(|l| Some((l, kind(l)?))).collect();
            let shut = cut(map.steps());
            let mut open = shut;
            if !doors.is_empty() {
                let mut opened = CollisionMap::clone(map);
                for (loc, kind) in &doors {
                    loc.apply(kind, &mut opened, false);
                }
                open = cut(opened.steps());
                self.doors.extend(doors.iter().map(|(l, _)| place(l)));
            }
            // The many upper floors with nothing on them share one.
            let shared = if level == 0 { None } else { empty.iter().find(|e| ***e == open).cloned() };
            let shared = shared.unwrap_or_else(|| {
                let new = Arc::new(open);
                if level > 0 && empty.len() < 4 {
                    empty.push(new.clone());
                }
                new
            });
            self.squares.push(Square { shut: (open != shut).then(|| Box::new(shut)), open: shared, region: vec![0; SQUARE * SQUARE].into() });
            self.index[level << 16 | (x as usize) << 8 | z as usize] = self.squares.len() as u16;
        }
    }

    /// Takes away the step between two tiles side by side, and those that cross it at an angle.
    fn forbid(&mut self, (level, x, z): Tile, (_, tx, tz): Tile) {
        let (dx, dz) = (tx - x, tz - z);
        for (fx, fz, dx, dz) in [(x, z, dx, dz), (x, z, dx + dz, dz + dx), (x, z, dx - dz, dz - dx), (x + dz, z + dx, dx - dz, dz - dx), (x - dz, z - dx, dx + dz, dz + dx)] {
            if let (Some((square, column, bit)), Some(dir)) = (self.find((level, fx, fz)), OFFSETS.iter().position(|o| *o == (dx, dz))) {
                Arc::make_mut(&mut self.squares[square].open)[dir][column] &= !(1 << bit);
            }
        }
    }

    /// The square that a tile is in, and where in it.
    #[inline]
    fn find(&self, (level, x, z): Tile) -> Option<(usize, usize, usize)> {
        let square = (x >> 6) as usize;
        if x < 0 || z < 0 || square > 0xff || z >> 6 > 0xff {
            return None;
        }
        let place = *self.index.get((level as usize) << 16 | square << 8 | (z >> 6) as usize)?;
        Some((place.checked_sub(1)? as usize, x as usize & 63, z as usize & 63))
    }

    /// Gives every tile the number of the region it is in.
    fn connect(&mut self) {
        let mut stack = Vec::new();
        let mut region = 0;
        let starts: Vec<_> = (0..self.index.len()).filter(|&i| self.index[i] != 0).collect();
        for start in starts {
            let (level, x, z) = ((start >> 16) as u8, (start >> 8 & 0xff) as i32 * 64, (start & 0xff) as i32 * 64);
            for tile in 0..SQUARE * SQUARE {
                let tile = (level, x + (tile / SQUARE) as i32, z + (tile % SQUARE) as i32);
                if self.region(tile) != 0 {
                    continue;
                }
                region += 1;
                stack.push(tile);
                while let Some(tile @ (level, x, z)) = stack.pop() {
                    let Some((square, column, bit)) = self.find(tile) else { continue };
                    let square = &mut self.squares[square];
                    let mark = &mut square.region[column * SQUARE + bit];
                    if *mark != 0 {
                        continue;
                    }
                    *mark = region;
                    let ways = OFFSETS.iter().enumerate().filter(|(dir, _)| square.open[*dir][column] >> bit & 1 != 0);
                    stack.extend(ways.map(|(_, (dx, dz))| (level, x + dx, z + dz)));
                }
            }
        }
        for square in &mut self.squares {
            if square.region.iter().all(|r| *r == square.region[0]) {
                square.region = [square.region[0]].into();
            }
        }
    }

    fn region(&self, tile: Tile) -> u32 {
        self.find(tile).map_or(0, |(square, x, z)| {
            let region = &self.squares[square].region;
            region[if region.len() == 1 { 0 } else { x * SQUARE + z }]
        })
    }

    pub fn is_door(&self, tile: Tile) -> bool {
        self.doors.contains(&tile)
    }

    /// Bytes that this takes, more or less.
    pub fn size(&self) -> usize {
        let square = |s: &Square| s.region.len() * 4 + size_of::<Bits>() * (s.shut.is_some() as usize) + size_of::<Bits>() / Arc::strong_count(&s.open);
        self.index.len() * 2 + self.squares.iter().map(square).sum::<usize>()
    }

    /// The nearest tile to another that there is a way to.
    fn nearest(&self, region: u32, (level, x, z): Tile, reach: i32) -> Option<Tile> {
        for far in 0..=reach {
            let side = |a: i32| (-far..=far).flat_map(move |b| [(a, b), (b, a)]);
            let ring = side(-far).chain(side(far)).filter(|&(dx, dz)| self.region((level, x + dx, z + dz)) == region);
            if let Some((dx, dz)) = ring.min_by_key(|(dx, dz)| (dx * dx + dz * dz, *dx, *dz)) {
                return Some((level, x + dx, z + dz));
            }
        }
        None
    }

    /// The quickest way on one level, through doors other than the given ones. If there is none, one
    /// to the nearest tile within `reach` that there is a way to.
    pub fn route(&self, from: Tile, to: Tile, reach: i32, closed: &[Tile]) -> Option<Route> {
        let region = self.region(from);
        if region == 0 || from.0 != to.0 {
            return None;
        }
        let end = self.nearest(region, to, reach)?;
        let tiles = self.search(from, end, closed)?;
        Some(Route { tiles, complete: end == to })
    }

    fn search(&self, (level, fx, fz): Tile, (_, tx, tz): Tile, closed: &[Tile]) -> Option<Vec<(u16, u16)>> {
        // Doors block some step onto, off or past their tile.
        let near = |x: i32, z: i32| closed.iter().any(|&(l, cx, cz)| l == level && (cx - x).abs() <= 1 && (cz - z).abs() <= 1);
        let left = |x: i32, z: i32| (tx - x).abs().max((tz - z).abs()) as u32;
        SEARCH.with_borrow_mut(|s| {
            let Search { seen, used, queue } = s;
            for i in used.drain(..) {
                seen[i] = None;
            }
            queue.iter_mut().for_each(Vec::clear);
            seen.resize_with(self.squares.len(), || None);
            let mut look = |square: usize, tile: usize, cost: u32, dir: u8| {
                let page = seen[square].get_or_insert_with(|| {
                    used.push(square);
                    vec![(0, 0); SQUARE * SQUARE].into()
                });
                let known = &mut page[tile];
                let better = known.0 == 0 || cost < known.0;
                if better {
                    *known = (cost, dir);
                }
                (better, *known)
            };
            let (square, x, z) = self.find((level, fx, fz))?;
            look(square, x * SQUARE + z, 1, 8);
            let mut total = 1 + left(fx, fz);
            queue[total as usize % 16].push((fx as u16, fz as u16, 1));
            let mut empty = 0;
            loop {
                let Some((x, z, cost)) = queue[total as usize % 16].pop() else {
                    total += 1;
                    empty += 1;
                    if empty == 16 {
                        return None;
                    }
                    continue;
                };
                empty = 0;
                let (x, z) = (x as i32, z as i32);
                let Some((place, column, bit)) = self.find((level, x, z)) else { continue };
                if look(place, column * SQUARE + bit, u32::MAX, 0).1.0 != cost {
                    continue;
                }
                if (x, z) == (tx, tz) {
                    break;
                }
                let square = &self.squares[place];
                for dir in ORDER {
                    let can = |bits: &Bits| bits[dir][column] >> bit & 1 != 0;
                    if !can(&square.open) {
                        continue;
                    }
                    let door = square.shut.as_ref().is_some_and(|s| !can(s));
                    if door && !closed.is_empty() && near(x, z) {
                        continue;
                    }
                    let (nx, nz) = (x + OFFSETS[dir].0, z + OFFSETS[dir].1);
                    let Some((place, column, bit)) = self.find((level, nx, nz)) else { continue };
                    let cost = cost + if door { DOOR } else { 1 };
                    if look(place, column * SQUARE + bit, cost, dir as u8).0 {
                        queue[(cost + left(nx, nz)) as usize % 16].push((nx as u16, nz as u16, cost));
                    }
                }
            }
            let mut tiles = vec![(tx as u16, tz as u16)];
            let (mut x, mut z) = (tx, tz);
            while (x, z) != (fx, fz) {
                let (place, column, bit) = self.find((level, x, z))?;
                let dir = look(place, column * SQUARE + bit, u32::MAX, 0).1.1;
                let (dx, dz) = *OFFSETS.get(dir as usize)?;
                (x, z) = (x - dx, z - dz);
                tiles.push((x as u16, z as u16));
            }
            tiles.reverse();
            Some(tiles)
        })
    }
}

const _: () = assert!(SIZE == MARGIN * 2 + SQUARE + 8);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Ground;

    /// Two squares side by side with random walls, and a wall with one door across the first.
    fn world(doors: bool) -> WorldMap {
        let mut state = 5u32;
        let mut below = |n: i32| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as i32 % n
        };
        let mut maps = [CollisionMap::default(), CollisionMap::default()];
        // Both see the same tiles, 64 apart.
        let each = |maps: &mut [CollisionMap; 2], act: &dyn Fn(&mut CollisionMap, i32)| {
            act(&mut maps[0], 0);
            act(&mut maps[1], -64);
        };
        for _ in 0..900 {
            let (x, z, shape, angle) = (below(150), below(64) + 16, below(4) as u8, below(4) as u8);
            each(&mut maps, &|m, by| m.set_wall(x + by, z, shape, angle, false, true));
        }
        for z in 16..80 {
            each(&mut maps, &|m, by| m.set_wall(40 + by, z, 0, 0, false, true));
        }
        let shut = [0, 1].map(|i| cut(maps[i].steps()));
        each(&mut maps, &|m, by| m.set_wall(40 + by, 50, 0, 0, false, false));
        let open = [0, 1].map(|i| cut(maps[i].steps()));
        let mut world = WorldMap { index: vec![0; LEVELS << 16].into(), squares: Vec::new(), doors: HashSet::new() };
        for i in 0..2 {
            let shut = (doors && open[i] != shut[i]).then(|| Box::new(shut[i]));
            world.squares.push(Square { open: Arc::new(open[i]), shut, region: vec![0; SQUARE * SQUARE].into() });
            world.index[(10 + i) << 8 | 10] = i as u16 + 1;
        }
        world.connect();
        world
    }

    #[test]
    fn routes_are_the_shortest() {
        let world = world(false);
        let can = |x: i32, z: i32, dir: usize| world.find((0, x, z)).is_some_and(|(s, x, z)| world.squares[s].open[dir][x] >> z & 1 != 0);
        let from = (0, 700, 670);
        // Plain breadth-first search.
        let (mut steps, mut queue, mut next) = (HashMap::from([((700, 670), 0)]), vec![(700, 670)], 0);
        while let Some(&(x, z)) = queue.get(next) {
            next += 1;
            for (dir, (dx, dz)) in OFFSETS.into_iter().enumerate() {
                let to = (x + dx, z + dz);
                if can(x, z, dir) && world.find((0, to.0, to.1)).is_some() && !steps.contains_key(&to) {
                    steps.insert(to, steps[&(x, z)] + 1);
                    queue.push(to);
                }
            }
        }
        assert!(steps.len() > 4000, "{}", steps.len());
        for i in 0..400 {
            let to = (640 + i * 37 % 128, 640 + i * 53 % 64);
            let route = world.route(from, (0, to.0, to.1), 0, &[]);
            assert_eq!(route.as_ref().map(|r| r.tiles.len() - 1), steps.get(&to).copied(), "{to:?}");
            for pair in route.iter().flat_map(|r| r.tiles.windows(2)) {
                let [(ax, az), (bx, bz)] = [pair[0], pair[1]].map(|(x, z)| (x as i32, z as i32));
                let dir = OFFSETS.iter().position(|&o| o == (bx - ax, bz - az)).unwrap();
                assert!(can(ax, az, dir));
            }
        }
    }

    #[test]
    fn one_way_doors_open_from_one_side() {
        let mut world = world(true);
        let (west, east) = ((0, 663, 674), (0, 664, 674));
        world.forbid(east, west);
        let (one, other) = ((0, 655, 675), (0, 670, 675));
        assert!(world.route(one, other, 0, &[]).is_some_and(|r| r.complete));
        assert_eq!(world.route(other, one, 0, &[]), None);
    }

    #[test]
    fn doors_can_be_avoided() {
        let world = world(true);
        let (from, to, door) = ((0, 655, 675), (0, 670, 675), (0, 664, 674));
        let route = world.route(from, to, 0, &[]).unwrap();
        assert!(route.complete && route.tiles.windows(2).any(|p| p[0].0 == 663 && p[1] == (664, 674)));
        assert_eq!(world.route(from, to, 0, &[door]), None);
        assert!(!world.route(from, (0, 670, 9000), 20, &[]).is_some_and(|r| r.complete));
    }
}
