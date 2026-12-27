//! Breadth-first routes over the build area, in the original's order so that the server agrees.

use lc_cache::{CollisionMap, SIZE, config::LocType};
use std::cell::RefCell;

/// When a route counts as arrived. Standing on the destination tile always does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    Tile,
    /// Next to something of this size, on a side that is not blocked.
    Beside { width: i32, length: i32, blocked_sides: u8 },
    /// Where a wall or wall decoration can be used.
    Wall { shape: u8, angle: u8 },
}

impl Goal {
    /// Where to stand to use a loc.
    pub fn of_loc(kind: &LocType, shape: u8, angle: u8) -> Goal {
        if !matches!(shape, 10 | 11 | 22) {
            return Goal::Wall { shape, angle };
        }
        let (width, length) = (kind.width as i32, kind.length as i32);
        let sides = kind.forceapproach as u32;
        let (width, length) = if angle & 1 == 1 { (length, width) } else { (width, length) };
        Goal::Beside { width, length, blocked_sides: ((sides << angle & 0xf) + (sides >> (4 - angle))) as u8 }
    }
}

struct Scratch {
    /// How each tile was reached, as the way back: bits north 1, east 2, south 4, west 8.
    back: [u8; SIZE * SIZE],
    cost: [u16; SIZE * SIZE],
    queue: Vec<(u8, u8)>,
}

const START: u8 = 99;
/// Direction (clockwise from north-west), x, z and way back, in the order they are tried.
const STEPS: [(usize, i32, i32, u8); 8] =
    [(7, -1, 0, 2), (3, 1, 0, 8), (5, 0, -1, 1), (1, 0, 1, 4), (6, -1, -1, 3), (4, 1, -1, 9), (0, -1, 1, 6), (2, 1, 1, 12)];

thread_local! {
    static SCRATCH: RefCell<Box<Scratch>> = RefCell::new(Box::new(Scratch { back: [0; SIZE * SIZE], cost: [0; SIZE * SIZE], queue: Vec::new() }));
}

/// The corners of a route from the first to walk to up to the destination, in build area tiles.
/// With `nearest`, a blocked destination settles for the closest tile around it.
pub fn find_route(map: &CollisionMap, from: (i32, i32), to: (i32, i32), goal: Goal, nearest: bool) -> Option<Vec<(u8, u8)>> {
    let inside = |(x, z): (i32, i32)| (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&z);
    if !inside(from) {
        return None;
    }
    SCRATCH.with_borrow_mut(|s| {
        let Scratch { back, cost, queue } = &mut **s;
        back.fill(0);
        queue.clear();
        queue.push((from.0 as u8, from.1 as u8));
        back[CollisionMap::index(from.0, from.1)] = START;
        cost[CollisionMap::index(from.0, from.1)] = 0;

        let mut end = None;
        let mut next = 0;
        while let Some(&(x, z)) = queue.get(next) {
            next += 1;
            let (x, z) = (x as i32, z as i32);
            let arrived = (x, z) == to
                || match goal {
                    Goal::Tile => false,
                    Goal::Beside { width, length, blocked_sides } => map.reaches_loc(x, z, to.0, to.1, width, length, blocked_sides),
                    Goal::Wall { shape, angle } => map.reaches_wall(x, z, to.0, to.1, shape, angle),
                };
            if arrived {
                end = Some((x, z));
                break;
            }
            let reached = cost[CollisionMap::index(x, z)] + 1;
            for (dir, dx, dz, way_back) in STEPS {
                let (nx, nz) = (x + dx, z + dz);
                if inside((nx, nz)) && back[CollisionMap::index(nx, nz)] == 0 && map.can_step(x, z, dir) {
                    back[CollisionMap::index(nx, nz)] = way_back;
                    cost[CollisionMap::index(nx, nz)] = reached;
                    queue.push((nx as u8, nz as u8));
                }
            }
        }
        if end.is_none() && nearest {
            let around = (to.0 - 1..=to.0 + 1).flat_map(|x| (to.1 - 1..=to.1 + 1).map(move |z| (x, z)));
            let reached = around.filter(|&t| inside(t) && back[CollisionMap::index(t.0, t.1)] != 0);
            end = reached.map(|t| (cost[CollisionMap::index(t.0, t.1)], t)).filter(|&(c, _)| c < 100).min_by_key(|&(c, _)| c).map(|(_, t)| t);
        }

        let (mut x, mut z) = end?;
        let mut corners = vec![(x as u8, z as u8)];
        let mut dir = back[CollisionMap::index(x, z)];
        while (x, z) != from {
            let way = back[CollisionMap::index(x, z)];
            if way != dir {
                dir = way;
                corners.push((x as u8, z as u8));
            }
            x += (way >> 1 & 1) as i32 - (way >> 3 & 1) as i32;
            z += (way & 1) as i32 - (way >> 2 & 1) as i32;
        }
        corners.reverse();
        Some(corners)
    })
}

/// Every tile that can be walked to from one place. Answers many questions for the price of one route.
pub struct Reach {
    seen: Box<[bool]>,
}

impl Reach {
    pub fn new(map: &CollisionMap, from: (i32, i32)) -> Self {
        let mut reach = Reach { seen: vec![false; SIZE * SIZE].into() };
        if !Self::inside(from) {
            return reach;
        }
        let mut queue = vec![from];
        reach.seen[CollisionMap::index(from.0, from.1)] = true;
        while let Some((x, z)) = queue.pop() {
            for (dir, dx, dz, _) in STEPS {
                let to = (x + dx, z + dz);
                if Self::inside(to) && !reach.seen[CollisionMap::index(to.0, to.1)] && map.can_step(x, z, dir) {
                    reach.seen[CollisionMap::index(to.0, to.1)] = true;
                    queue.push(to);
                }
            }
        }
        reach
    }

    fn inside((x, z): (i32, i32)) -> bool {
        (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&z)
    }

    /// Whether [`find_route`] would find a way.
    pub fn reaches(&self, map: &CollisionMap, to: (i32, i32), goal: Goal) -> bool {
        let seen = |x, z| Self::inside((x, z)) && self.seen[CollisionMap::index(x, z)];
        let around = |width: i32, length: i32, arrives: &dyn Fn(i32, i32) -> bool| {
            (to.0 - 1..=to.0 + width).any(|x| (to.1 - 1..=to.1 + length).any(|z| seen(x, z) && arrives(x, z)))
        };
        seen(to.0, to.1)
            || match goal {
                Goal::Tile => false,
                Goal::Beside { width, length, blocked_sides } => around(width, length, &|x, z| map.reaches_loc(x, z, to.0, to.1, width, length, blocked_sides)),
                Goal::Wall { shape, angle } => around(1, 1, &|x, z| map.reaches_wall(x, z, to.0, to.1, shape, angle)),
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_agrees_with_routes() {
        let mut map = CollisionMap::default();
        let mut state = 7u32;
        let mut below = |n: u32| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) % n
        };
        for _ in 0..1500 {
            let (x, z) = (below(104) as i32, below(104) as i32);
            map.set_wall(x, z, below(4) as u8, below(4) as u8, false, true);
            map.set_ground(below(104) as i32, below(104) as i32, true);
        }
        let from = (50, 50);
        map.set_ground(50, 50, false);
        let reach = Reach::new(&map, from);
        let mut found = [0; 2];
        for _ in 0..2000 {
            let to = (below(104) as i32, below(104) as i32);
            let goal = match below(3) {
                0 => Goal::Tile,
                1 => Goal::Beside { width: 1 + below(3) as i32, length: 1 + below(3) as i32, blocked_sides: below(16) as u8 },
                _ => Goal::Wall { shape: below(10) as u8, angle: below(4) as u8 },
            };
            let ours = reach.reaches(&map, to, goal);
            assert_eq!(ours, find_route(&map, from, to, goal, false).is_some(), "{to:?} {goal:?}");
            found[ours as usize] += 1;
        }
        assert!(found[0] > 50 && found[1] > 50, "{found:?}");
    }
}
