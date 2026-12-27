//! Sprites, text, tables and single triangles against `golden/flat.mts`.
mod common;

use common::{Golden, Rng, backdrop, jag};
use lc_render::*;
use std::sync::Arc;

const CLIPS: [[i32; 4]; 2] = [[0, 0, 512, 334], [37, 21, 300, 211]];

fn clipped(golden: &mut Golden, name: &str, mut draw: impl FnMut(&mut Canvas)) {
    for (i, [x0, y0, x1, y1]) in CLIPS.into_iter().enumerate() {
        let mut canvas = backdrop(512, 334);
        canvas.set_clip(x0, y0, x1, y1);
        draw(&mut canvas);
        golden.image(&format!("{name}/clip{i}"), &canvas);
    }
}

fn rects(golden: &mut Golden) {
    clipped(golden, "2d/rects", |c| {
        let mut r = Rng(1);
        for i in 0..300 {
            let (x, y, w, h) = (r.range(-60, 520), r.range(-60, 340), r.range(1, 90), r.range(1, 90));
            let (rgb, a) = (r.range(0, 1 << 24) as u32, r.range(0, 257) as u32);
            match i % 8 {
                0 => c.fill_rect(x, y, w, h, rgb),
                1 => c.fill_rect_trans(x, y, w, h, rgb, a),
                2 => c.draw_rect(x, y, w, h, rgb),
                3 => c.draw_rect_trans(x, y, w, h, rgb, a),
                4 => c.hline(x, y, w, rgb),
                5 => c.vline(x, y, h, rgb),
                6 => c.fill_rect_trans(x, y, w, 1, rgb, a),
                _ => c.fill_rect_trans(x, y, 1, h, rgb, a),
            }
        }
    });
}

fn sprites(golden: &mut Golden, media: &lc_io::JagFile) {
    let list = [
        ("mapback", 0), ("compass", 0), ("invback", 0), ("cross", 0), ("cross", 3), ("cross", 7), ("headicons", 0), ("headicons", 2),
        ("mapscene", 0), ("mapscene", 5), ("mapfunction", 0), ("mapfunction", 9), ("hitmarks", 1), ("sideicons", 3), ("scrollbar", 0),
        ("mod_icons", 1),
    ];
    for (name, n) in list {
        clipped(golden, &format!("sprite/{name}{n}"), |c| {
            let mut r = Rng(n as u32 + 7);
            let mut a = IndexedSprite::load(media, name, n).unwrap();
            let mut b = Sprite::load(media, name, n).unwrap();
            for i in 0..24 {
                let (x, y, alpha) = (r.range(-40, 512), r.range(-40, 334), r.range(0, 257) as u32);
                match i % 4 {
                    0 => a.draw(c, x, y),
                    1 => b.draw(c, x, y),
                    2 => b.draw_trans(c, x, y, alpha),
                    _ => b.draw_opaque(c, x, y),
                }
            }
            a.adjust(40, -30, 90);
            b.adjust(-50, 60, 10);
            a.draw(c, 60, 40);
            b.draw(c, 140, 40);
            a.hflip();
            b.hflip();
            a.draw(c, 60, 100);
            b.draw(c, 140, 100);
            a.vflip();
            b.vflip();
            a.draw(c, 60, 160);
            b.draw(c, 140, 160);
            a.trim();
            b.trim();
            a.draw(c, 220, 40);
            b.draw(c, 220, 100);
            a.halve();
            a.draw(c, 220, 160);
        });
    }

    let mut c = backdrop(512, 334);
    let compass = Sprite::load(media, "compass", 0).unwrap();
    let lines: Vec<(i32, i32)> = (0..33).map(|i: i32| (i - 16).abs() >> 1).map(|l| (l, 33 - 2 * l)).collect();
    for i in 0..40 {
        let (x, y, zoom) = (i % 10 * 50, i / 10 * 80, 100 + i * 9);
        compass.draw_rotated(&mut c, [x, y, 33, 33], (25, 25), i as f64 * 0.37, zoom, None);
        compass.draw_rotated(&mut c, [x, y + 38, 33, 33], (25, 25), (i * 51) as f64 / 326.11, zoom, Some(&lines));
    }
    let mut mask = IndexedSprite { pixels: (0..512 * 334).map(|i| ((i % 7) & 1) as u8).collect(), ..Default::default() };
    mask.frame.width = 512;
    let icon = Sprite::load(media, "headicons", 1).unwrap();
    icon.draw_masked(&mut c, 300, 200, &mask);
    icon.draw_masked(&mut c, -5, 320, &mask);
    golden.image("sprite/rotated", &c);
}

fn fonts(golden: &mut Golden, title: &lc_io::JagFile) {
    let texts = [
        "The quick brown fox jumps over 13 lazy dogs!",
        "@red@Red @gre@green@str@ struck @or2@orange",
        "No @end tag @@@ here @x@",
        "Caf\u{e9} \u{a3}50, 100% [ok] {no} ~`^|\\",
    ];
    for (name, quill) in [("p11_full", false), ("p12_full", false), ("b12_full", false), ("q8_full", true)] {
        let f = Font::load(title, name, quill).unwrap();
        let mut metrics = vec![f.height];
        metrics.extend(texts.map(|t| f.width(t)));
        metrics.extend(texts.map(|t| f.tagged_width(t)));
        metrics.extend((0..=255u8).map(|c| f.width((c as char).encode_utf8(&mut [0; 4]))));
        golden.check(&format!("font/{name}/metrics"), metrics);
        clipped(golden, &format!("font/{name}"), |c| {
            for (i, t) in texts.into_iter().enumerate() {
                let i = i as i32;
                let y = 20 + i * 80;
                f.draw(c, t, -10, y, 0xffcc00);
                f.draw_centred(c, t, 256, y + 10, 0x00ccff);
                f.draw_tagged(c, t, 20, y + 20, 0xffffff, i % 2 == 0);
                f.draw_tagged_centred(c, t, 250, y + 30, 0x808080, i % 2 == 1);
                f.draw_jittered(c, t, 30, y + 40, 0xff8800, i % 2 == 0, 1234 + i as i64);
                f.draw_wave(c, t, 256, y + 50, 0xff00ff, 17 + i, Wave::Vertical);
                f.draw_wave(c, t, 256, y + 60, 0xffff00, 29 + i, Wave::Both);
                f.draw_wave(c, t, 256, y + 70, 0x00ffff, 31 + i, Wave::Shake { age: i * 25 });
                f.draw_right(c, t, 511, y + 75, 0x33ff66, true);
            }
        });
    }
}

/// What the reference computes while `Math.random` returns 0.5.
fn noisy(brightness: f64) -> f64 {
    brightness + 0.5 * 0.03 - 0.015
}

fn tables(golden: &mut Golden, textures: &Arc<TextureSet>) {
    golden.check("table/sin", (0..2048).map(sin));
    golden.check("table/cos", (0..2048).map(cos));
    for low in [false, true] {
        for brightness in [0.9, 0.8, 0.7, 0.6] {
            let palette = Palette::new(textures.clone(), noisy(brightness), low);
            if !low {
                golden.check(&format!("table/colours{brightness}"), (0..0x10000).map(|i| palette.rgb(i) as i32));
            }
            for id in 0..50 {
                if let Some(texels) = palette.texels(id) {
                    let name = format!("table/texture{id}-{brightness}-{}", if low { "low" } else { "high" });
                    golden.check(&name, texels.iter().map(|&t| t as i32));
                }
            }
        }
    }
}

fn triangles(golden: &mut Golden, textures: &Arc<TextureSet>) {
    let ranges = [([0, 512], [0, 334], 24), ([-80, 600], [-80, 420], 700), ([-3000, 3000], [-3000, 3000], 6000), ([0, 511], [-40, 380], 200)];
    for low in [false, true] {
        let palette = Palette::new(textures.clone(), noisy(0.8), low);
        for kind in ["flat", "gouraud", "smooth", "textured"] {
            if low && kind != "textured" {
                continue;
            }
            for (range, &(xs, ys, size)) in ranges.iter().enumerate() {
                for trans in if kind == "textured" { &[0][..] } else { &[0, 100, 255] } {
                    let mut canvas = backdrop(512, 334);
                    let mut pen = Pen::new(&canvas);
                    pen.smooth = kind == "smooth";
                    pen.transparency = *trans;
                    let mut raster = Raster { canvas: &mut canvas, palette: &palette, pen: &mut pen };
                    let mut r = Rng(range as u32 * 10 + *trans as u32 + 3);
                    for i in 0..400 {
                        let (ox, oy) = (r.range(xs[0], xs[1]), r.range(ys[0], ys[1]));
                        let mut x = [0; 3].map(|_| ox + r.range(-size, size + 1));
                        let mut y = [0; 3].map(|_| oy + r.range(-size, size + 1));
                        if i % 9 == 0 {
                            y[1] = y[0];
                        }
                        if i % 11 == 0 {
                            y[2] = y[1];
                        }
                        if i % 13 == 0 {
                            x[2] = x[0];
                        }
                        let c = [0; 3].map(|_| r.range(0, 65536));
                        let mut point = || [r.range(-1500, 1500), r.range(-1500, 1500), r.range(50, 3000)];
                        let plane = TexturePlane { origin: point(), u: point(), v: point() };
                        let texture = r.range(0, 50) as usize;
                        let t = Triangle { x, y };
                        match kind {
                            "flat" => raster.flat(&t, palette.rgb(c[0])),
                            "textured" => raster.textured(&t, c.map(|v| v & 0x7f), &plane, texture),
                            _ => raster.gouraud(&t, c),
                        }
                    }
                    golden.image(&format!("triangle/{kind}{}/{range}/{trans}", if low { "-low" } else { "" }), &canvas);
                }
            }
        }
    }
}

#[test]
fn flat_drawing_matches_the_reference() {
    let (Some(title), Some(media), Some(textures)) = (jag("title"), jag("media"), jag("textures")) else { return };
    let mut golden = Golden::load("flat.txt");
    let textures = Arc::new(TextureSet::load(&textures));
    rects(&mut golden);
    sprites(&mut golden, &media);
    fonts(&mut golden, &title);
    tables(&mut golden, &textures);
    triangles(&mut golden, &textures);
    golden.finish();
}
