//! Compares with what the original engine answered, as `harness/answers.sh` recorded it.

use lc_server::{
    route::*,
    script::{Script, Scripts},
    store::FileStore,
    types::{Paths, Types, Val},
    vm::{Host, Outcome, State, Status},
};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};

fn harness() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.harness")
}

fn answers(name: &str) -> Vec<Vec<Value>> {
    let text = std::fs::read_to_string(harness().join("answers").join(name)).unwrap_or_default();
    text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn ints(values: &[Value]) -> Vec<i32> {
    values.iter().filter_map(|v| Some(v.as_i64()? as i32)).collect()
}

fn terrain(v: i32) -> Terrain {
    [Terrain::Normal, Terrain::Blocked, Terrain::Indoors, Terrain::Outdoors, Terrain::Sight][v as usize]
}

/// Fails with the first few differences.
fn settle(checked: usize, wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong[..wrong.len().min(12)].join("\n"));
    println!("{checked} answers are the same");
}

#[test]
fn routes() {
    let mut map = Collision::new();
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in answers("routes.txt") {
        let (what, v) = (line[0].as_str().unwrap(), ints(&line[1..]));
        let add = line[1] == true;
        let expected = line.last().unwrap();
        let got: Value = match what {
            "zone" => {
                map.allocate(v[0], v[1], 0);
                continue;
            }
            "loc" => {
                map.change_loc(v[0], v[1], line[4] == true, v[2], v[3], true, v[4], v[5], 0, add);
                continue;
            }
            "floor" | "roof" => {
                map.change(v[1], v[2], 0, if what == "floor" { flag::FLOOR } else { flag::ROOF }, add);
                continue;
            }
            "npc" | "block" | "player" => {
                let mask = [flag::NPC_OCC, flag::BLOCK_NPC_AND_PLAYERS, flag::PLAYER_OCC][["npc", "block", "player"].iter().position(|&n| n == what).unwrap()];
                map.change_area(Area::new(v[1], v[2], v[0], v[0]), 0, mask, add);
                continue;
            }
            "travel" => map.can_travel(0, v[0], v[1], v[2], v[3], v[4], v[5] as u32, terrain(v[6])).into(),
            "sight" => map.line_of_sight(0, Area::new(v[0], v[1], v[2], v[3]), Area::new(v[4], v[5], v[6], v[7]), v[8] as u32).into(),
            "walk" => map.line_of_walk(0, Area::new(v[0], v[1], v[2], v[3]), Area::new(v[4], v[5], v[6], v[7])).into(),
            "naive" => {
                let end = map.find_naive_path(0, Area::new(v[0], v[1], v[2], v[2]), Area::new(v[3], v[4], v[5], v[6]), v[7] as u32, terrain(v[8]));
                end.into_iter().map(|p| vec![p.0, p.1]).collect::<Vec<_>>().into()
            }
            _ => {
                let (to, how) = (Area::new(v[3], v[4], v[5], v[6]), Approach { angle: v[7], shape: v[8], closed_sides: v[9] as u32 });
                if what == "reach" {
                    map.reached(0, v[0], v[1], v[2], to, how).into()
                } else {
                    map.find_path(0, v[0], v[1], v[2], to, how).into_iter().map(|p| vec![p.0, p.1]).collect::<Vec<_>>().into()
                }
            }
        };
        checked += 1;
        if got != *expected {
            wrong.push(format!("{} but got {got}", serde_json::to_string(&line).unwrap()));
        }
    }
    settle(checked, wrong);
}

struct Nothing;
impl Host for Nothing {
    type Context = ();
    fn command(&mut self, op: u16, _: &mut State<()>) -> Outcome {
        Err(format!("{} needs a world", lc_server::op::name(op)))
    }
}

#[test]
fn scripts() {
    let lines = answers("scripts.txt");
    if lines.is_empty() {
        return;
    }
    let paths = Paths { pack: harness().join("engine/data/pack"), content: harness().join("content") };
    let scripts = Scripts::load(&paths.pack.join("server")).unwrap();
    let types = Types::load(&paths, &FileStore::open(&paths.pack).unwrap(), true).unwrap();
    let mut wrong = Vec::new();
    for line in &lines {
        let args: Vec<Val> = line[1].as_array().unwrap().iter().map(|v| v.as_i64().map_or_else(|| Val::Str(v.as_str().unwrap().into()), |v| Val::Int(v as i32))).collect();
        let script = match line[0].as_i64() {
            Some(id) => scripts.get(id as i32).unwrap().clone(),
            None => {
                let code = line[0]["code"].as_array().unwrap().iter().map(|c| ints(c.as_array().unwrap())).map(|c| (c[0] as u16, c[1])).collect();
                Arc::new(Script::of_code("test", code, serde_json::from_value(line[0]["texts"].clone()).unwrap()))
            }
        };
        let mut state = State::new(script.clone(), &args, ());
        let ran = state.run(&scripts, &types, &mut Nothing);
        let status = if ran == Ok(Status::Finished) { 1 } else { -1 };
        let (left, texts) = if status == 1 { state.results() } else { Default::default() };
        let got: Value = vec![line[0].clone(), line[1].clone(), status.into(), state.count().into(), left.into(), texts.into()].into();
        if got.as_array() != Some(line) {
            wrong.push(format!("{} {}\n    but got {got} {:?}", script.name, serde_json::to_string(line).unwrap(), ran.err()));
        }
    }
    settle(lines.len(), wrong);
}

fn check_map(name: &str, members: bool) {
    let lines = answers(name);
    let Some(totals) = lines.first() else { return };
    let paths = Paths { pack: harness().join("engine/data/pack"), content: harness().join("content") };
    let types = Arc::new(Types::load(&paths, &FileStore::open(&paths.pack).unwrap(), members).unwrap());
    let (ground, spawns) = lc_server::map::load(&types, &paths).unwrap();
    let mix = |sum: i32, parts: &[(i32, i32)]| parts.iter().fold(sum.wrapping_mul(31), |sum, (v, by)| sum.wrapping_add(v * by));
    let npcs = spawns.iter().fold(0, |sum, s| mix(sum, &[(s.kind, 7), (s.at.x, 3), (s.at.z, 5), (s.at.level, 1)]));
    let [_, locs, objs] = ground.totals();
    assert_eq!(ints(totals), [spawns.len() as i32, npcs, locs as i32, objs as i32]);
    let mut wrong = Vec::new();
    for line in lines[1..].iter().map(|l| ints(l)) {
        let (bx, bz, level) = (line[0] << 6, line[1] << 6, line[2]);
        let tiles: Vec<u8> = (0..4096).flat_map(|i| ground.collision.get(bx + (i >> 6), bz + (i & 63), level).to_be_bytes()).collect();
        let (mut locs, mut objs) = (0, 0);
        for zone in 0..64 {
            let zone = lc_server::coord::zone_index(bx + ((zone & 7) << 3), bz + (zone >> 3 << 3), level);
            for l in ground.locs_in(zone).map(|id| &ground.locs[id]) {
                locs = mix(locs, &[(l.form.kind, 7), (l.form.shape, 11), (l.form.angle, 13), (l.at.x, 3), (l.at.z, 5)]);
            }
            for o in ground.objs_in(zone).map(|id| &ground.objs[id]) {
                objs = mix(objs, &[(o.kind, 7), (o.count, 11), (o.at.x, 3), (o.at.z, 5)]);
            }
        }
        let got = vec![line[0], line[1], level, lc_io::crc32(&tiles), locs, objs];
        if got != line {
            wrong.push(format!("{line:?} but got {got:?}"));
        }
    }
    settle(lines.len() - 1, wrong);
}

#[test]
fn whole_map() {
    check_map("map.txt", true);
}

#[test]
fn whole_free_map() {
    check_map("map-free.txt", false);
}
