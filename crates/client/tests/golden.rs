//! Compares with fixtures recorded from the reference client (`harness/golden.sh`). Needs the packed
//! game files from `harness/setup.sh`, and skips itself without them.

use lc_cache::{
    CollisionMap, FileIndex, MapSource, SIZE, Scene,
    config::{Configs, Ops},
    interface::{Button, Interfaces, Kind},
    unpack_file,
};
use lc_client::{Goal, find_route};
use lc_io::{JagFile, crc32};
use std::{fmt::Display, fs, path::PathBuf};

const GOLDEN: &str = include_str!("golden.txt");

fn pack(name: &str) -> Option<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.harness/engine/data/pack").join(name);
    fs::read(&path).map_err(|_| eprintln!("skipped: no {}", path.display())).ok()
}

fn archive(name: &str) -> Option<JagFile> {
    Some(JagFile::new(pack(&format!("client/{name}"))?).unwrap())
}

trait Show {
    fn show(&self) -> String;
}
impl Show for bool {
    fn show(&self) -> String {
        (*self as u8).to_string()
    }
}
macro_rules! show_number { ($($t:ty)*) => { $(impl Show for $t { fn show(&self) -> String { self.to_string() } })* } }
show_number!(u8 u16 i16 i32);
impl Show for Option<Box<str>> {
    fn show(&self) -> String {
        self.as_deref().unwrap_or("").to_owned()
    }
}
impl Show for (u16, u16) {
    fn show(&self) -> String {
        format!("{}>{}", self.0, self.1)
    }
}
impl Show for (u16, u8) {
    fn show(&self) -> String {
        format!("{}>{}", self.0, self.1)
    }
}
impl<T: Show> Show for [T] {
    fn show(&self) -> String {
        self.iter().map(Show::show).collect::<Vec<_>>().join("/")
    }
}
impl<T: Show> Show for Box<[T]> {
    fn show(&self) -> String {
        (**self).show()
    }
}
impl Show for Ops {
    fn show(&self) -> String {
        self[..].show()
    }
}
macro_rules! line { ($($v:expr),* $(,)?) => { [$($v.show()),*].join(";") } }

fn check(name: &str, lines: Vec<String>) {
    let count = lines.len();
    let text: String = lines.into_iter().map(|l| l + "\n").collect();
    if let Ok(dir) = std::env::var("DUMP") {
        fs::write(format!("{dir}/{name}.rs.txt"), &text).unwrap();
    }
    let got = format!("config {name} {count} {:08x}", crc32(text.as_bytes()));
    assert!(GOLDEN.lines().any(|l| l == got), "{name} differs from the reference: run with DUMP=dir here and in golden.sh");
}

#[test]
fn configs() {
    let Some(config) = archive("config") else { return };
    let c = Configs::load(&config).unwrap();
    let loc = |t: &lc_cache::config::LocType| {
        let models = if t.has_shapes { t.models.show() } else { t.models.iter().map(|m| m.0).collect::<Vec<_>>().show() };
        line!(
            Some(models.into_boxed_str()), t.name, t.desc, t.recol, t.width, t.length, t.blockwalk, t.blockrange, t.active, t.hillskew, t.sharelight, t.occlude, t.anim, t.wallwidth,
            t.ambient, t.contrast, t.op, t.mapfunction, t.mapscene, t.mirror, t.shadow, t.resizex, t.resizey, t.resizez, t.offsetx, t.offsety, t.offsetz, t.forceapproach, t.forcedecor,
            t.breakroutefinding, t.raiseobject, t.multiloc, t.multivarbit
        )
    };
    check("loc", c.locs.iter().map(loc).collect());
    let npc = |t: &lc_cache::config::NpcType| {
        line!(
            t.name, t.desc, t.size, t.models, t.heads, t.readyanim, t.walkanim, t.walkanim_b, t.walkanim_r, t.walkanim_l, t.recol, t.op, t.minimap, t.vislevel, t.resizeh, t.resizev,
            t.alwaysontop, t.ambient, t.contrast, t.headicon, t.turnspeed
        )
    };
    check("npc", c.npcs.iter().map(npc).collect());
    let obj = |t: &lc_cache::config::ObjType| {
        line!(
            t.model, t.name, t.desc, t.recol, t.zoom2d, t.xan2d, t.yan2d, t.zan2d, t.xof2d, t.yof2d, t.stackable, t.cost, t.members, t.op, t.iop, t.manwear, t.manwear2, t.manwear3,
            t.manwear_offset, t.womanwear, t.womanwear2, t.womanwear3, t.womanwear_offset, t.manhead, t.manhead2, t.womanhead, t.womanhead2, t.count_obj, t.certlink, t.certtemplate,
            t.resizex, t.resizey, t.resizez, t.ambient, t.contrast, t.team
        )
    };
    check("obj", c.objs.iter().map(obj).collect());
    let seq = |t: &lc_cache::config::SeqType| {
        let frames = |f: fn(&lc_cache::config::SeqFrame) -> i32| t.frames.iter().map(f).collect::<Vec<_>>();
        line!(
            frames(|f| f.frame), frames(|f| f.iframe), frames(|f| f.delay), t.loops, t.walkmerge, t.reachforward, t.priority, t.replaceheldleft, t.replaceheldright, t.maxloops,
            (t.preanim_move as i32), (t.postanim_move as i32), t.duplicatebehaviour
        )
    };
    check("seq", c.seqs.iter().map(seq).collect());
    // The reference keeps six colours, although the format allows ten.
    check("spot", c.spots.iter().map(|t| line!(t.model, t.anim, t.recol_s[..6], t.recol_d[..6], t.resizeh, t.resizev, t.angle, t.ambient, t.contrast)).collect());
    check("varbit", c.varbits.iter().map(|t| line!(t.basevar, t.startbit, t.endbit)).collect());
    check("idk", c.idks.iter().map(|t| line!(t.part, t.models, t.recol_s.map(|c| c as i32)[..6], t.recol_d.map(|c| c as i32)[..6], t.heads[..5], t.disable)).collect());
}

#[test]
fn interfaces() {
    let Some(data) = archive("interface") else { return };
    let interfaces = Interfaces::load(&data).unwrap();
    let last = GOLDEN.lines().find_map(|l| l.strip_prefix("config interface ")?.split(' ').next()?.parse::<u16>().ok()).unwrap();
    let join = |v: &[&dyn Display]| v.iter().map(ToString::to_string).collect::<Vec<_>>().join("/");
    let int = |b: bool| b as u8;
    let lines = (0..last).map(|id| {
        let Some(t) = interfaces.get(id) else { return String::new() };
        let mut parts: [String; 8] = Default::default();
        let kind = match &t.kind {
            Kind::Layer { scroll_height, hide, children } => {
                let list = |f: fn(&lc_cache::interface::Child) -> i32| children.iter().map(f).collect::<Vec<_>>().show();
                parts[0] = join(&[scroll_height, &int(*hide), &list(|c| c.id as i32), &list(|c| c.x as i32), &list(|c| c.y as i32)]);
                0
            }
            Kind::Unused => 1,
            Kind::Inv { swap, ops, usable, replace, margin, .. } => {
                parts[1] = join(&[&int(*swap), &int(*ops), &int(*usable), &int(*replace), &margin.0, &margin.1]);
                2
            }
            Kind::Rect { fill, colours: c } => {
                parts[2] = int(*fill).to_string();
                parts[4] = join(&[&c.normal, &c.active, &c.over, &c.active_over]);
                3
            }
            Kind::Text { font, text, active_text, colours: c } => {
                parts[3] = join(&[&font.id, &int(font.centre), &int(font.shadow), text, active_text]);
                parts[4] = join(&[&c.normal, &c.active, &c.over, &c.active_over]);
                4
            }
            Kind::Graphic { .. } => 5,
            Kind::Model { model, active_model, anim, active_anim, zoom, xan, yan } => {
                parts[5] = join(&[model, active_model, anim, active_anim, zoom, xan, yan]);
                6
            }
            Kind::InvText { font, colour, margin, ops } => {
                parts[6] = join(&[&font.id, &int(font.centre), &int(font.shadow), colour, &margin.0, &margin.1, &int(*ops)]);
                7
            }
        };
        let button = match t.button {
            Button::None => 0,
            Button::Ok => 1,
            Button::Target => 2,
            Button::Close => 3,
            Button::Toggle => 4,
            Button::Select => 5,
            Button::Continue => 6,
        };
        let iop = if matches!(kind, 2 | 7) { t.iop.iter().map(|o| o.as_deref().unwrap_or("")).collect::<Vec<_>>().join("/") } else { String::new() };
        if t.button == Button::Target || kind == 2 {
            parts[7] = join(&[&t.target_verb, &t.target_base, &t.target_mask]);
        }
        let conditions = |f: fn(&lc_cache::interface::Condition) -> i32| t.conditions.iter().map(f).collect::<Vec<_>>().show();
        let head = line!(t.layer, kind, button, t.clientcode, t.width, t.height, t.trans, t.over_layer);
        [
            head,
            conditions(|c| c.comparator as i32),
            conditions(|c| c.operand as i32),
            t.scripts.show(),
            parts[..7].join(";"),
            iop,
            parts[7].clone(),
            t.button_text.to_string(),
        ]
        .join(";")
    });
    check("interface", lines.collect());
}

/// Reads the map archive of the server's on-disk cache.
fn map_file(dat: &[u8], idx: &[u8], id: u16) -> Option<Vec<u8>> {
    let g3 = |b: &[u8]| (b[0] as usize) << 16 | (b[1] as usize) << 8 | b[2] as usize;
    let entry = idx.get(id as usize * 6..id as usize * 6 + 6)?;
    let (size, mut sector) = (g3(entry), g3(&entry[3..]));
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let block = &dat[sector * 520..];
        out.extend_from_slice(&block[8..8 + (size - out.len()).min(512)]);
        sector = g3(&block[4..]);
    }
    if out.is_empty() { None } else { unpack_file(&out) }
}

struct Rng(u32);
impl Rng {
    fn below(&mut self, n: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 % n as u32) as i32
    }
}

#[test]
fn collision_and_routes() {
    let (Some(config), Some(list), Some(dat), Some(idx)) = (archive("config"), archive("versionlist"), pack("main_file_cache.dat"), pack("main_file_cache.idx4")) else { return };
    let configs = Configs::load(&config).unwrap();
    let index = FileIndex::load(&list).unwrap();
    let mut rng = Rng(0x2545_f491);
    let mut compared = 0;
    for want in GOLDEN.lines().filter(|l| l.starts_with("zone")) {
        let numbers: Vec<i32> = want.split(' ').skip(1).take(2).map(|n| n.parse().unwrap()).collect();
        let zone = (numbers[0], numbers[1]);
        assert_eq!((rng.below(8), rng.below(8)), (zone.0 % 8, zone.1 % 8), "generators out of step at {want}");
        let load = |id| map_file(&dat, &idx, id).map(Into::into);
        let sources = Scene::squares(zone)
            .into_iter()
            .filter_map(|(x, z)| index.map_square(x, z).map(|f| MapSource { x, z, land: load(f.land), locs: load(f.locs) }))
            .collect();
        let scene = Scene::build(zone, sources, &configs.locs);
        let flags = |map: &CollisionMap| {
            let tiles = (0..SIZE as i32).flat_map(|x| (0..SIZE as i32).map(move |z| (x, z)));
            crc32(&tiles.flat_map(|(x, z)| map.get(x, z).to_le_bytes()).collect::<Vec<u8>>())
        };

        let (mut routes, mut found) = (Vec::<u8>::new(), 0);
        for _ in 0..100 {
            let map = &scene.collision[(rng.below(8) == 0) as usize];
            let (x, z) = (1 + rng.below(102), 1 + rng.below(102));
            let to = ((x + rng.below(41) - 20).clamp(0, 103), (z + rng.below(41) - 20).clamp(0, 103));
            let (kind, a, b, c, shape) = (rng.below(3), rng.below(4), rng.below(4), rng.below(16), rng.below(10));
            let goal = match kind {
                0 => Goal::Tile,
                1 => Goal::Beside { width: a + 1, length: b + 1, blocked_sides: c as u8 },
                _ => Goal::Wall { shape: shape as u8, angle: a as u8 },
            };
            // As the packet is written: opcode, size, run, start and the turns after it.
            let mut sent: Vec<i32> = Vec::new();
            if let Some(route) = find_route(map, (x, z), to, goal, kind == 0 && a == 0) {
                found += 1;
                let route = &route[..route.len().min(25)];
                let (sx, sz) = (route[0].0 as i32, route[0].1 as i32);
                sent.extend([234, route.len() as i32 * 2 + 3, 0, sx, sz]);
                sent.extend(route[1..].iter().flat_map(|&(x, z)| [x as i32 - sx, z as i32 - sz]));
            }
            routes.extend((sent.len() as u16).to_le_bytes());
            routes.extend(sent.iter().flat_map(|&v| (v as u16).to_le_bytes()));
        }
        let levels = scene.collision.each_ref().map(|m| format!("{:08x}", flags(m))).join(" ");
        assert_eq!(format!("zone {} {} {levels} {found} {:08x}", zone.0, zone.1, crc32(&routes)), want);
        compared += 1;
    }
    assert!(compared > 50);
}
