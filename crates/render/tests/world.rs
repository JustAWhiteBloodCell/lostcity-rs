//! Compares whole scenes with the reference client.

mod common;

use common::{CacheFiles, Cast, Golden, Rng, game, jag, palettes};
use lc_cache::{FileIndex, Layer, MapSource, config::Configs};
use lc_render::*;

/// Tiles, with the level the player is on.
const PLACES: [(i32, i32, u8); 12] = [
    (3222, 3218, 0),
    (3210, 3424, 0),
    (2965, 3380, 1),
    (2850, 3170, 0),
    (3293, 3180, 0),
    (2660, 3305, 2),
    (3100, 9500, 0),
    (2850, 9580, 0),
    (3160, 3960, 0),
    (2540, 4716, 0),
    (2142, 4641, 1),
    (3208, 3220, 2),
];

struct Game {
    assets: RenderAssets,
    config: Configs,
    index: FileIndex,
    maps: CacheFiles,
    landmarks: Vec<IndexedSprite>,
}

fn random_loc(r: &mut Rng, config: &Configs, wanted: Option<u8>) -> (u16, u8) {
    loop {
        let id = r.range(0, config.locs.len() as i32) as u16;
        let kind = &config.locs[id as usize];
        if !kind.models.is_empty() {
            let shape = if kind.has_shapes { kind.models[r.range(0, kind.models.len() as i32) as usize].1 } else { 10 };
            if wanted.is_none_or(|w| w == shape) {
                return (id, shape);
            }
        }
    }
}

impl Game {
    fn sources(&self, zone: (i32, i32)) -> Vec<MapSource> {
        let mut sources = Vec::new();
        for x in (zone.0 - 6) / 8..=(zone.0 + 6) / 8 {
            for z in (zone.1 - 6) / 8..=(zone.1 + 6) / 8 {
                let files = self.index.map_square(x, z);
                let read = |id: u16| self.maps.get(id as usize).map(Into::into);
                sources.push(MapSource { x, z, land: files.and_then(|f| read(f.land)), locs: files.and_then(|f| read(f.locs)) });
            }
        }
        sources
    }

    fn scene(&self, golden: &mut Golden, renderer: &mut Renderer, palette: &Palette, name: &str, place: usize, steps: u32) {
        let Game { assets, config, landmarks, .. } = self;
        let (x, z, level) = PLACES[place];
        let zone = (x >> 3, z >> 3);
        let base = lc_cache::Scene::base_of(zone);
        let sources = self.sources(zone);
        let mut r = Rng(place as u32 + 1);
        let mut cycle = 1000;
        let mut full = Renderer::default();
        let mut parts = 0;
        let cast = Cast::new(config);

        let only = World::only_level(palette.low_detail(), level, &sources);
        let mut random = || 0.5;
        let mut world = World::build(
            &mut Build { assets, config, cycle, random: &mut random },
            Terrain::load(base, &sources),
            &load_locs(base, &sources),
            only,
        );
        let grid = |size: i32| (0..4).flat_map(move |l| (0..size).flat_map(move |x| (0..size).map(move |z| (l, x, z))));
        golden.check(&format!("{name}/heights"), grid(105).map(|(l, x, z)| world.relief.heights.get(l, x, z)));
        golden.check(&format!("{name}/flags"), grid(104).map(|(l, x, z)| world.relief.flags.get(l, x, z) as i32));

        let maps = |golden: &mut Golden, world: &World, when: &str| {
            for level in 0..4 {
                let map = world.draw_map(palette, config, level, landmarks);
                golden.check(&format!("{name}/map/{when}/{level}"), map.pixels.iter().map(|&p| p as i32));
                let symbols = world.map_functions(config, level).into_iter();
                golden.check(&format!("{name}/symbols/{when}/{level}"), symbols.flat_map(|(f, x, z)| [f as i32, x as i32, z as i32]));
            }
        };
        maps(golden, &world, "new");

        let objs = |world: &mut World, r: &mut Rng, count: i32| {
            for _ in 0..count {
                let (x, z) = (r.range(20, 84) as u8, r.range(20, 84) as u8);
                let mut pile: Vec<_> = (0..r.range(1, 5)).map(|_| (r.range(0, config.objs.len() as i32) as u16, r.range(1, 2000))).collect();
                world.set_objs(config, (level, x, z), &mut pile);
            }
        };
        objs(&mut world, &mut r, 200);

        for shot in 0..8 {
            let varps: Vec<i32> = (0..4000).map(|_| if shot & 1 == 1 { r.next() as i32 } else { 0 }).collect();
            if shot > 2 {
                for i in 0..80 {
                    let edge = r.range(0, 6) == 0;
                    let (x, z) = if edge { (r.range(0, 104), r.range(95, 104)) } else { (r.range(30, 74), r.range(30, 74)) };
                    let (id, mut shape) = random_loc(&mut r, config, (i >= 60).then_some(2));
                    let mut layer = Layer::of_shape(shape);
                    let angle = r.range(0, 4) as u8;
                    if shape == 4 {
                        shape = r.range(4, 9) as u8;
                    }
                    if shape == 10 {
                        shape = r.range(10, 12) as u8;
                    }
                    let mut new = Some((id, shape, angle));
                    if r.range(0, 4) == 0 {
                        new = None;
                        layer = Layer::ALL[r.range(0, 4) as usize];
                    }
                    let level = if r.range(0, 2) == 0 { level } else { r.range(0, 4) as u8 };
                    let build = &mut Build { assets, config, cycle, random: &mut random };
                    let tile = (level, x as u8, z as u8);
                    world.change_loc(build, tile, layer, new);
                    if r.range(0, 2) == 0 {
                        let seq = cast.random_seq(&mut r, |s| s.frames.len() > 1) as u16;
                        world.animate_loc(build, tile, Layer::of_shape(shape), shape, angle, seq);
                    }
                }
                objs(&mut world, &mut r, 20);
            }

            let at = |r: &mut Rng| (if shot % 4 == 0 { r.range(0, 104) } else { r.range(30, 74) }) * 128 + r.range(0, 128);
            let (x, z) = (at(&mut r), at(&mut r));
            let mut camera = [x, world.relief.height_at(x, z, level) - r.range(100, 1300), z];
            let (pitch, yaw) = (r.range(128, 384), r.range(0, 2048));
            let top_level = if r.range(0, 3) == 0 { r.range(level as i32, 4) as u8 } else { 3 };

            let height = |x: i32, z: i32| world.relief.height_at(x, z, level);
            let position = |r: &mut Rng, m: &mut Mobile| {
                m.x = (camera[0] >> 7) * 128 + r.range(-12, 13) * 128 + 64;
                m.z = (camera[2] >> 7) * 128 + r.range(-12, 13) * 128 + 64;
                if r.range(0, 2) == 0 {
                    m.x += r.range(-64, 64);
                    m.z += r.range(-64, 64);
                }
                m.y = height(m.x, m.z);
                m.yaw = r.range(0, 2048);
            };
            let mut mobiles = Vec::new();
            for i in 0..40 {
                let r = &mut r;
                let mut m;
                if i < 14 {
                    let mut body = cast.player(r, 1000 * place as u32 + 100 * shot + i as u32);
                    m = Mobile::new(MobileKind::Body(body));
                    position(r, &mut m);
                    body.reaches = r.range(0, 2) == 0;
                    if r.range(0, 5) == 0 {
                        let (id, shape) = random_loc(r, config, None);
                        let angle = r.range(0, 4) as u8;
                        let mut near = |v: i32| ((v >> 7) + r.range(-2, 3)).clamp(0, 103);
                        let (x, z) = (near(m.x), near(m.z));
                        let h = |dx: i32, dz: i32| world.relief.heights.get(level as usize, x + dx, z + dz);
                        let (cx, cz) = (x * 128 + 64, z * 128 + 64);
                        let facing = r.range(0, 4) * 512;
                        let (x0, x1) = (x + r.range(-2, 1), x + r.range(0, 3));
                        let (z0, z1) = (z + r.range(-2, 1), z + r.range(0, 3));
                        body.still = false;
                        body.carried = Some(CarriedLoc {
                            id,
                            shape,
                            angle,
                            corners: [h(0, 0), h(1, 0), h(1, 1), h(0, 1)],
                            at: [cx, height(cx, cz), cz],
                            facing,
                            min_tile: (x0, z0),
                            max_tile: (x1, z1),
                        });
                    }
                    m.kind = MobileKind::Body(body);
                    m.typecode = if i == 0 { 2047 } else { i } << 14;
                } else if i < 30 {
                    let id = r.range(0, config.npcs.len() as i32) as u16;
                    let kind = &config.npcs[id as usize];
                    let anim = if r.range(0, 2) != 0 { cast.random_seq(r, |s| s.frames.len() > 1) } else { -1 };
                    let mut body = cast.body(r, Look::Npc(id), kind.readyanim, kind.walkanim, anim);
                    m = Mobile::new(MobileKind::Body(body));
                    position(r, &mut m);
                    body.reaches = r.range(0, 2) == 0;
                    m.kind = MobileKind::Body(body);
                    m.typecode = (i << 14) + 0x2000_0000;
                } else {
                    let id = r.range(0, config.spots.len() as i32) as u16;
                    let frame = cast.frame_of(r, config.spots[id as usize].anim);
                    m = Mobile::new(MobileKind::Spot { id, frame });
                    position(r, &mut m);
                    m.y -= r.range(0, 200);
                    if i < 36 {
                        m.kind = MobileKind::Projectile { id, frame, pitch: r.range(0, 2048) };
                    } else {
                        m.yaw = 0;
                    }
                }
                mobiles.push(m);
            }

            for again in 0..2 {
                let name = format!("{name}/{shot}/{again}");
                cycle += r.range(1, 60);
                let mut canvas = Canvas::new(512, 334);
                let mouse = Some((r.range(0, 512), r.range(0, 334)));
                let click = Some((r.range(0, 512), r.range(0, 334)));
                let view = View { camera, pitch, yaw, top_level, level, mouse, click, cycle, varps: &varps };
                let clicked = renderer.draw_world(&mut canvas, palette, assets, config, &mut world, &view, &mut mobiles);
                renderer.pen.animate_textures(1 + again, palette);
                golden.image(&name, &canvas);
                golden.check(&format!("{name}/picked"), std::iter::once(renderer.picked().len() as i32).chain(renderer.picked().iter().copied()));
                golden.check(&format!("{name}/clicked"), clicked.map_or([-1; 2], |(x, z)| [x as i32, z as i32]));
                golden.check(&format!("{name}/heights"), mobiles.iter().flat_map(|m| [m.extent, m.height]));

                // From the same place, little by little, which must look as if all of it was drawn.
                if steps > 0 {
                    full.draw_world(&mut Canvas::new(512, 334), palette, assets, config, &mut world, &view, &mut mobiles.clone());
                    full.pen.animate_textures(1 + again, palette);
                }
                for step in 0..steps {
                    for m in &mut mobiles {
                        match r.range(0, 12) {
                            0 => m.x += r.range(-200, 200),
                            1 => m.yaw = r.range(0, 2048),
                            2 => m.y -= 10,
                            _ => {}
                        }
                    }
                    if step == 3 {
                        let gone = r.range(0, mobiles.len() as i32) as usize;
                        mobiles.remove(gone);
                    }
                    cycle += r.range(0, 12);
                    let mouse = mouse.filter(|_| step != 1).map(|(x, y)| (x + 40 * (step as i32 / 2), y));
                    let view = View { camera, pitch, yaw, top_level, level, mouse, click: click.filter(|_| step == 2), cycle, varps: &varps };
                    let mut copy = mobiles.clone();
                    let mut whole = Canvas::new(512, 334);
                    full.forget();
                    let expected = full.draw_world(&mut whole, palette, assets, config, &mut world, &view, &mut copy);
                    let clicked = renderer.draw_world(&mut canvas, palette, assets, config, &mut world, &view, &mut mobiles);
                    assert!(canvas.pixels() == whole.pixels(), "{name}, step {step}");
                    assert_eq!((clicked, renderer.picked()), (expected, full.picked()), "{name}, step {step}");
                    renderer.pen.animate_textures(1, palette);
                    full.pen.animate_textures(1, palette);
                    parts += !renderer.changed() as u32;
                }
                camera[0] += r.range(-60, 60);
                camera[2] += r.range(-60, 60);
            }
        }
        maps(golden, &world, "changed");
        assert_eq!(steps > 0, parts > 0, "a scene without changes should be recognised");
        assert!(assets.take_wanted().is_empty());
    }
}

fn load() -> Option<(Game, Vec<Palette>)> {
    let (Some((assets, config)), Some(palettes), Some(maps), Some(list)) = (game(), palettes(), CacheFiles::open(4), jag("versionlist"))
    else {
        return None;
    };
    let media = jag("media").unwrap();
    let landmarks = (0..).map_while(|n| IndexedSprite::load(&media, "mapscene", n)).collect();
    let game = Game { assets, config, index: FileIndex::load(&list).unwrap(), maps, landmarks };
    Some((game, palettes.into()))
}

#[test]
fn scenes_match_the_reference() {
    let Some((game, palettes)) = load() else { return };
    let mut golden = Golden::load("world.txt");
    for (palette, detail) in palettes.iter().zip(["high", "low"]) {
        let mut renderer = Renderer::default();
        for place in 0..PLACES.len() {
            game.scene(&mut golden, &mut renderer, palette, &format!("{detail}/{place}"), place, 0);
        }
    }
    golden.finish();
}

/// A renderer that saw the frame before draws the same as one that did not.
#[test]
fn unchanged_parts_are_right() {
    let Some((game, palettes)) = load() else { return };
    // The comparison is with a full drawing, so what this records does not matter.
    for place in 0..PLACES.len() {
        game.scene(&mut Golden::default(), &mut Renderer::default(), &palettes[0], &format!("steps/{place}"), place, 6);
    }
}
