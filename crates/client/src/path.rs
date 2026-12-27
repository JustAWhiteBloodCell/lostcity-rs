//! Breadth-first routes over the build area, in the original's order so that the server agrees.

use lc_cache::{CollisionMap, SIZE};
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
