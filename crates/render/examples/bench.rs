//! Times scenes and models, and writes a picture of each if given a directory:
//! `cargo run --release -p lc-render --example bench [-- <directory>]`

#[path = "../tests/common/mod.rs"]
mod common;

use common::{CacheFiles, Cast, Rng, game, jag, palettes};
use flate2::{Compression, write::ZlibEncoder};
use lc_cache::{FileIndex, MapSource};
use lc_io::crc32;
use lc_render::*;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

fn write_png(path: &Path, canvas: &Canvas) {
    let (w, h) = (canvas.width() as u32, canvas.height() as u32);
    let mut rows = ZlibEncoder::new(Vec::new(), Compression::default());
    for row in canvas.pixels().chunks(w as usize) {
        rows.write_all(&[0]).unwrap();
        rows.write_all(&row.iter().flat_map(|p| p.to_be_bytes()[1..].to_vec()).collect::<Vec<_>>()).unwrap();
    }
    let header = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [(b"IHDR", header), (b"IDAT", rows.finish().unwrap()), (b"IEND", Vec::new())] {
        out.extend((data.len() as u32).to_be_bytes());
        let body = [&name[..], &data].concat();
        out.extend(&body);
        out.extend((crc32(&body) as u32).to_be_bytes());
    }
    std::fs::write(path, out).unwrap();
    println!("wrote {}", path.display());
}

/// Milliseconds per call: the median and the 99th percentile.
fn time(name: &str, count: usize, mut f: impl FnMut(usize)) {
    let mut times: Vec<f64> = (0..count)
        .map(|i| {
            let start = Instant::now();
            f(i);
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{name:<44} {:>8.3} ms median {:>8.3} ms p99", times[count / 2], times[count * 99 / 100]);
}

fn main() {
    let start = Instant::now();
    let (Some((assets, config)), Some(palettes), Some(maps), Some(list)) = (game(), palettes(), CacheFiles::open(4), jag("versionlist"))
    else {
        return;
    };
    println!("loaded everything in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    let index = FileIndex::load(&list).unwrap();
    let shots = std::env::args().nth(1);
    let cast = Cast::new(&config);
    let media = jag("media").unwrap();
    let landmarks: Vec<_> = (0..).map_while(|n| IndexedSprite::load(&media, "mapscene", n)).collect();

    for (place, x, z) in [("lumbridge", 3222, 3218), ("varrock", 3210, 3424), ("falador", 2965, 3380)] {
        let zone = (x >> 3, z >> 3);
        let base = lc_cache::Scene::base_of(zone);
        let sources: Vec<MapSource> = lc_cache::Scene::squares(zone)
            .into_iter()
            .map(|(x, z)| {
                let files = index.map_square(x, z);
                let read = |id: u16| maps.get(id as usize).map(Into::into);
                MapSource { x, z, land: files.and_then(|f| read(f.land)), locs: files.and_then(|f| read(f.locs)) }
            })
            .collect();
        for (palette, detail) in palettes.iter().zip(["high", "low"]) {
            let only = World::only_level(palette.low_detail(), 0, &sources);
            let mut world = None;
            time(&format!("{place} {detail}: build"), 15, |_| {
                let build = &mut Build { assets: &assets, config: &config, cycle: 0, random: &mut || 0.5 };
                world = Some(World::build(build, Terrain::load(base, &sources), &load_locs(base, &sources), only));
            });
            let mut world = world.unwrap();

            let mut r = Rng(7);
            let centre = ((x - base.0) * 128 + 64, (z - base.1) * 128 + 64);
            let mut mobiles: Vec<Mobile> = (0..40)
                .map(|i| {
                    let mut m = Mobile::new(MobileKind::Body(if i < 20 {
                        cast.player(&mut r, i)
                    } else {
                        let id = r.range(0, 400) as u16;
                        let kind = &config.npcs[id as usize];
                        cast.body(&mut r, Look::Npc(id), kind.readyanim, kind.walkanim, -1)
                    }));
                    (m.x, m.z) = (centre.0 + r.range(-9, 10) * 128, centre.1 + r.range(-9, 10) * 128);
                    m.y = world.relief.height_at(m.x, m.z, 0);
                    m.yaw = r.range(0, 2048);
                    m
                })
                .collect();

            // The usual camera: behind the player, turning around.
            let mut renderer = Renderer::default();
            let mut canvas = Canvas::new(512, 334);
            let mut frame = |world: &mut World, mobiles: &mut [Mobile], pitch: i32, yaw: i32, cycle: i32| {
                let distance = pitch * 3 + 600;
                let back = (cos(pitch) * distance) >> 16;
                let camera = [
                    centre.0 + ((sin(yaw) * back) >> 16),
                    world.relief.height_at(centre.0, centre.1, 0) - 50 - ((sin(pitch) * distance) >> 16),
                    centre.1 - ((cos(yaw) * back) >> 16),
                ];
                let view = View { camera, pitch, yaw, top_level: 3, cycle, mouse: Some((256, 167)), ..Default::default() };
                renderer.draw_world(&mut canvas, palette, &assets, &config, world, &view, mobiles);
                renderer.pen.animate_textures(1, palette);
            };
            for (what, pitch) in [("low camera", 140), ("high camera", 340)] {
                time(&format!("{place} {detail}: frame, {what}"), 256, |i| frame(&mut world, &mut mobiles, pitch, i as i32 * 8, i as i32));
            }
            time(&format!("{place} {detail}: frame without mobiles"), 256, |i| frame(&mut world, &mut [], 140, i as i32 * 8, i as i32));
            let mut map = Sprite::default();
            time(&format!("{place} {detail}: map"), 64, |_| map = world.draw_map(palette, &config, 0, &landmarks));
            if let Some(dir) = shots.as_ref().filter(|_| place == "lumbridge") {
                let mut canvas = Canvas::new(512, 512);
                map.draw(&mut canvas, 0, 0);
                write_png(&Path::new(dir).join(format!("render-map-{detail}.png")), &canvas);
                frame(&mut world, &mut mobiles, 220, 300, 300);
                write_png(&Path::new(dir).join(format!("render-{place}-{detail}.png")), &canvas);
            }
        }
    }

    let mut renderer = Renderer::default();
    let mut canvas = Canvas::new(512, 334);
    let mut r = Rng(3);
    let bodies: Vec<Mobile> = (0..64).map(|i| Mobile::new(MobileKind::Body(cast.player(&mut r, i)))).collect();
    let mut draw = |canvas: &mut Canvas, i: usize| {
        let view = ObjectView { yaw: i as i32 * 32, eye_pitch: 128, at: [0, 300, 700], ..Default::default() };
        renderer.draw_mobile(canvas, &palettes[0], &assets, &config, &mut { bodies[i % 64] }, view);
    };
    time("one animated player, close up", 2048, |i| draw(&mut canvas, i));
    if let Some(dir) = shots {
        canvas.clear();
        draw(&mut canvas, 5);
        write_png(&Path::new(&dir).join("render-model.png"), &canvas);
    }
}
