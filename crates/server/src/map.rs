//! Fills the world from the packed maps.

use crate::{
    coord::{Coord, zone_index},
    ground::{Form, Ground},
    route::flag,
    types::{Error, Paths, Types},
};
use lc_io::Reader;
use std::{collections::HashSet, path::Path, sync::Arc};

const BLOCKED: u8 = 1;
/// The tile belongs to the level below, as under bridges.
const BRIDGE: u8 = 2;
const ROOF: u8 = 4;

/// An npc that the map has always had.
pub struct Spawn {
    pub at: Coord,
    pub kind: i32,
}

pub fn load(types: &Arc<Types>, paths: &Paths) -> Result<(Ground, Vec<Spawn>), Error> {
    let maps = paths.maps()?;
    let free = zones(&paths.content.join("maps/free2play.csv"))?;
    let mut ground = Ground::new(types.clone());
    ground.multiway = zones(&paths.content.join("maps/multiway.csv"))?;
    let mut spawns = Vec::new();
    let members = types.members;
    let is_free = |x: i32, z: i32| members || free.contains(&zone_index(x, z, 0));
    // One more tile all around, so that what stands on the border is there too.
    let in_reach = |x: i32, z: i32| is_free(x, z) || is_free(x + 1, z) || is_free(x - 1, z) || is_free(x, z + 1) || is_free(x, z - 1);

    for key in maps.keys("m") {
        let name = &key[1..];
        let corner = name.split_once('_').and_then(|(x, z)| Some((x.parse::<i32>().ok()? << 6, z.parse::<i32>().ok()? << 6)));
        let (bx, bz) = corner.ok_or_else(|| format!("there is a map called {key}"))?;
        let part = |letter: &str| maps.get(&format!("{letter}{name}")).unwrap_or_default();
        let place = |packed: i32| Coord::new(packed >> 12 & 3, bx + (packed >> 6 & 63), bz + (packed & 63));

        let mut r = Reader::new(part("n"));
        while r.remaining() > 0 {
            let at = place(r.g2());
            for _ in 0..r.g1() {
                let kind = r.g2();
                let t = types.npcs.get(kind).ok_or_else(|| format!("map {name} has an npc {kind}, which does not exist"))?;
                if is_free(at.x, at.z) && (members || !t.members) {
                    spawns.push(Spawn { at, kind });
                }
            }
        }
        let mut r = Reader::new(part("o"));
        while r.remaining() > 0 {
            let at = place(r.g2());
            for _ in 0..r.g1() {
                let (kind, count) = (r.g2(), r.g1());
                let t = types.objs.get(kind).ok_or_else(|| format!("map {name} has an obj {kind}, which does not exist"))?;
                if is_free(at.x, at.z) && (members || !t.members) {
                    ground.place_obj(at, kind, count);
                }
            }
        }

        let mut lands = vec![0u8; 4 << 12];
        let mut r = Reader::new(part("m"));
        for land in &mut lands {
            loop {
                match r.g1() {
                    0 => break,
                    1 => {
                        r.g1();
                        break;
                    }
                    2..=49 => drop(r.g1()),
                    code @ 50..=81 => *land = (code - 49) as u8,
                    _ => {}
                }
            }
        }
        // What the level becomes once bridges are taken into account.
        let settle = |packed: usize| {
            let level = (packed >> 12) as i32;
            if lands[packed & 0xfff | 1 << 12] & BRIDGE != 0 { level - 1 } else { level }
        };
        for (packed, &land) in lands.iter().enumerate() {
            let at = place(packed as i32);
            if !in_reach(at.x, at.z) {
                continue;
            }
            // Every zone has exactly one tile, or a few, whose coords both divide by seven.
            if (at.x & 63) % 7 == 0 && (at.z & 63) % 7 == 0 {
                ground.collision.allocate(at.x, at.z, at.level);
            }
            if land & ROOF != 0 {
                ground.collision.change(at.x, at.z, at.level, flag::ROOF, true);
            }
            let level = settle(packed);
            if land & BLOCKED != 0 && level >= 0 {
                ground.collision.change(at.x, at.z, level, flag::FLOOR, true);
            }
        }

        let mut r = Reader::new(part("l"));
        let mut kind = -1;
        loop {
            let step = r.gsmarts();
            if step == 0 {
                break;
            }
            kind += step;
            let mut packed = 0;
            loop {
                let step = r.gsmarts();
                if step == 0 {
                    break;
                }
                packed += step - 1;
                let info = r.g1();
                let level = settle(packed as usize & 0x3fff);
                let at = Coord { level, ..place(packed) };
                if !in_reach(at.x, at.z) || level < 0 {
                    continue;
                }
                let t = types.locs.get(kind).ok_or_else(|| format!("map {name} has a loc {kind}, which does not exist"))?;
                let form = Form { kind, shape: info >> 2, angle: info & 3 };
                if t.blockwalk {
                    ground.collision.change_loc(form.shape, form.angle, t.blockrange, t.width, t.length, t.active, at.x, at.z, level, true);
                }
                if t.active {
                    ground.place_loc(at, form);
                }
            }
        }
    }
    if !members {
        ground.collision.limits = Some(free);
    }
    Ok((ground, spawns))
}

/// Reads a list of zones, as `level_mx_mz_lx_lz` line by line.
fn zones(path: &Path) -> Result<HashSet<u32>, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let lines = text.lines().filter(|l| !l.is_empty() && !l.starts_with("//"));
    lines
        .map(|line| {
            let numbers: Vec<i32> = line.split('_').filter_map(|n| n.trim().parse().ok()).collect();
            let [level, mx, mz, lx, lz] = numbers[..] else { return Err(format!("{}: cannot read {line}", path.display()).into()) };
            Ok(zone_index((mx << 6) + lx, (mz << 6) + lz, level))
        })
        .collect()
}
