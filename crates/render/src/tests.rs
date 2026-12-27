//! Compares with the reference client what cannot be reached from outside the crate.

#[path = "../tests/common/mod.rs"]
mod common;

use crate::assets::LOC_LIGHT;
use crate::draw::{Eye, Picker, Posed};
use crate::tables::Turn;
use crate::*;
use common::{Cast, Golden, Rng, backdrop, game, palettes};
use lc_cache::config::{Configs, SeqType};
use std::sync::Arc;

struct Stage {
    assets: RenderAssets,
    config: Arc<Configs>,
    golden: Golden,
    palette: Palette,
    renderer: Renderer,
}

fn values(m: &Model) -> Vec<i32> {
    let b = m.bounds;
    let mut out = vec![m.x.len() as i32, m.faces.len() as i32, m.axes.len() as i32, b.above, b.below, b.radius, b.min_depth, b.max_depth];
    [&m.x, &m.y, &m.z].iter().for_each(|a| out.extend_from_slice(a));
    for (f, corners) in m.faces.iter().enumerate() {
        let kind = m.types.as_ref().map_or(0, |t| t[f]);
        out.extend(corners.map(i32::from));
        out.extend([kind as i32, m.priorities.as_ref().map_or(m.priority, |p| p[f] as i32), m.alpha.as_ref().map_or(0, |a| a[f] as i32)]);
        let shade = m.shade[f].map(i32::from);
        out.extend_from_slice(if kind & 1 == 0 { &shade } else { &shade[..1] });
        if kind & 2 != 0 {
            out.push(m.colours.as_ref().unwrap()[f] as i32);
        }
    }
    out.extend(m.axes.iter().flatten().map(|&v| v as i32));
    out
}

const LOW: [&str; 3] = ["high", "low", "smooth"];

impl Stage {
    fn lit(&self, id: usize) -> Model {
        let mut m = self.assets.model(id as u16).unwrap();
        m.light(LOC_LIGHT);
        m
    }

    fn views(seed: u32, above: i32) -> [ObjectView; 5] {
        let mut r = Rng(seed);
        std::array::from_fn(|i| {
            let zoom = [2000, 900, 450, 1300, 250][i];
            ObjectView {
                pitch: if i == 3 { r.range(0, 2048) } else { 0 },
                yaw: r.range(0, 2048),
                roll: if i == 4 { r.range(0, 2048) } else { 0 },
                eye_pitch: r.range(0, 512),
                at: [r.range(-zoom, zoom) >> 2, (r.range(-zoom, zoom) >> 2) + (above >> 1), zoom],
            }
        })
    }

    fn show(&mut self, name: &str, m: &Model, seed: u32) {
        let mut canvas = backdrop(512, 334);
        for view in Self::views(seed, m.bounds.above) {
            self.renderer.draw_object(&mut canvas, &self.palette, m, view);
        }
        self.golden.image(name, &canvas);
    }

    fn show_mobile(&mut self, name: &str, kind: MobileKind, seed: u32, size: bool) {
        let mut mobile = Mobile::new(kind);
        let Some(posed) = self.renderer.poser.pose(&self.assets, &self.config, &mut mobile) else {
            self.golden.check(&format!("{name}/size"), [-1]);
            return;
        };
        let b = posed.bounds;
        let pick = posed.pick_by_bounds as i32;
        if size {
            self.golden.check(&format!("{name}/size"), [mobile.height, b.above, b.radius, b.min_depth, b.max_depth, pick]);
        }
        let mut canvas = backdrop(512, 334);
        for view in Self::views(seed, b.above) {
            self.renderer.draw_mobile(&mut canvas, &self.palette, &self.assets, &self.config, &mut mobile, view);
        }
        self.golden.image(name, &canvas);
    }
}

/// Interface models: heads, objects, and the design screen, off-centre and clipped.
#[test]
fn figures_match_the_reference() {
    let (Some((assets, config)), Some([high, _])) = (game(), palettes()) else { return };
    let config = Arc::new(config);
    let config_ = config.clone();
    let cast = Cast::new(&config_);
    let mut s = Stage { assets, config, golden: Golden::load("figures.txt"), palette: high, renderer: Renderer::default() };
    let count = common::CacheFiles::open(1).unwrap().len() as i32;
    let talking: Vec<u16> = (0..s.config.npcs.len()).filter(|&id| !s.config.npcs[id].heads.is_empty()).map(|id| id as u16).collect();
    for n in 0..500 {
        let mut r = Rng(n + 1);
        let mut outfit = Outfit { gender: ((n / 5) & 1) as u8, ..Default::default() };
        let figure = match n % 5 {
            0 => Figure::Model(r.range(0, count) as u16),
            1 => Figure::NpcHead(talking[r.range(0, talking.len() as i32) as usize]),
            2 => {
                for worn in &mut outfit.worn {
                    *worn = match r.range(0, 3) {
                        1 => 256 + r.range(0, s.config.idks.len() as i32) as u16,
                        2 => 512 + r.range(0, s.config.objs.len() as i32) as u16,
                        _ => 0,
                    };
                }
                for (colour, choices) in outfit.colours.iter_mut().zip([12, 16, 16, 6, 8]) {
                    *colour = r.range(0, choices) as u8;
                }
                Figure::Head(outfit)
            }
            3 => Figure::Object(r.range(0, s.config.objs.len() as i32) as u16),
            _ => {
                let parts = [0; 7].map(|_| r.range(-1, s.config.idks.len() as i32)).map(|id| u16::try_from(id).ok());
                let mut colours = [0; 5];
                for (colour, choices) in colours.iter_mut().zip([12, 16, 16, 6, 8]) {
                    *colour = r.range(0, choices) as u8;
                }
                Figure::Design { parts, colours, ready_anim: 808 }
            }
        };
        let (mut primary, mut secondary) = (-1, -1);
        if n % 5 != 4 && r.range(0, 3) != 0 {
            let heads = |s: &SeqType| s.frames.len() > 1 && (n % 10 < 5 || s.frames.iter().any(|f| f.iframe != -1));
            let seq = cast.random_seq(&mut r, heads);
            let frame = &s.config.seqs[seq as usize].frames[cast.frame_of(&mut r, seq) as usize];
            (primary, secondary) = (frame.frame, frame.iframe);
        }
        let model = s.assets.figure(&s.config, figure, primary, secondary).unwrap();
        s.golden.check(&format!("figure/{n}/data"), values(&model));
        let mut canvas = backdrop(512, 334);
        canvas.set_clip(r.range(0, 100), r.range(0, 100), r.range(300, 512), r.range(200, 334));
        let middle = (r.range(50, 450), r.range(50, 300));
        let (pitch, yaw, zoom) = (r.range(0, 2048), r.range(0, 2048), r.range(300, 1500));
        let at = [0, (sin(pitch) * zoom) >> 16, (cos(pitch) * zoom) >> 16];
        s.renderer.draw_object_at(&mut canvas, &s.palette, &model, ObjectView { yaw, eye_pitch: pitch, at, ..Default::default() }, middle);
        s.golden.image(&format!("figure/{n}"), &canvas);
    }
    s.golden.finish();
}

/// Missing model files are asked for all at once, and the model appears when they are there.
#[test]
fn figures_wait_for_their_models() {
    let (Some((full, config)), Some(files)) = (game(), common::CacheFiles::open(1)) else { return };
    let assets = RenderAssets::new(files.len());
    let id = config.npcs.iter().position(|k| k.heads.len() > 1).unwrap() as u16;
    let figure = Figure::NpcHead(id);
    assert!(assets.figure(&config, figure, -1, -1).is_none());
    let mut heads = config.npcs[id as usize].heads.to_vec();
    heads.sort_unstable();
    heads.dedup();
    assert_eq!(assets.take_wanted(), heads);
    for id in heads {
        assets.add_model(id, files.get(id as usize).as_deref());
    }
    let (got, want) = (assets.figure(&config, figure, -1, -1).unwrap(), full.figure(&config, figure, -1, -1).unwrap());
    assert_eq!(values(&got), values(&want));
    assert!(assets.take_wanted().is_empty());
}

#[test]
fn models_match_the_reference() {
    let (Some((assets, config)), Some([high, low])) = (game(), palettes()) else { return };
    let config = Arc::new(config);
    let config_ = config.clone();
    let cast = Cast::new(&config_);
    let mut s = Stage { assets, config, golden: Golden::load("models.txt"), palette: high, renderer: Renderer::default() };
    let count = common::CacheFiles::open(1).unwrap().len();
    for from in (0..count).step_by(100) {
        let all: Vec<i32> = (from..count.min(from + 100)).flat_map(|id| values(&s.lit(id))).collect();
        s.golden.check(&format!("data/{from}"), all);
    }

    let mut palettes = [Some(low), None];
    for (mode, step) in [(0, 17), (1, 101), (2, 103)] {
        if mode > 0 {
            let old = std::mem::replace(&mut s.palette, palettes[mode - 1].take().unwrap());
            palettes[1].get_or_insert(old);
        }
        s.renderer.pen.smooth = mode == 2;
        for id in (0..count).step_by(step) {
            let m = s.lit(id);
            s.show(&format!("draw/{}/{id}", LOW[mode]), &m, id as u32 + 1);
        }
    }
    s.renderer.pen.smooth = false;

    for id in (0..s.config.objs.len()).step_by(37) {
        let m = s.assets.obj(&s.config, id as u16, [1, 5, 30, 1000][id & 3]).unwrap();
        s.show(&format!("obj/{id}"), &m, id as u32 + 1);
    }

    for id in 0..s.config.locs.len() {
        let kind = &s.config.locs[id];
        if kind.models.is_empty() || kind.anim == -1 && id % 23 != 0 || id % 3 != 0 {
            continue;
        }
        let mut r = Rng(id as u32 + 1);
        let shape = if kind.has_shapes { kind.models[r.range(0, kind.models.len() as i32) as usize].1 } else { 10 };
        let frames = match s.config.seqs.get(kind.anim as usize) {
            Some(seq) => seq.frames.iter().take(3).map(|f| f.frame).collect(),
            None => vec![-1, -1],
        };
        let mut all = Vec::new();
        for frame in frames {
            let corners = [0; 4].map(|_| r.range(-300, 0));
            let angle = r.range(0, 8) as u8;
            let Some(m) = s.assets.loc(&s.config, id as u16, shape, angle, frame) else { continue };
            let mut m = Model::clone(&m);
            s.assets.settle(&s.config, id as u16, &mut m, corners);
            if !kind.sharelight {
                all.extend(values(&m));
            }
            all.extend([m.raise, m.bounds.above]);
            all.extend_from_slice(&m.y);
        }
        s.golden.check(&format!("loc/{id}"), all);
    }

    for id in (0..s.config.npcs.len()).step_by(9) {
        let mut r = Rng(id as u32 + 1);
        let kind = &s.config.npcs[id];
        if kind.models.is_empty() {
            continue;
        }
        let anim = if r.range(0, 2) != 0 { cast.random_seq(&mut r, |s| s.frames.len() > 1) } else { -1 };
        let body = cast.body(&mut r, Look::Npc(id as u16), kind.readyanim, kind.walkanim, anim);
        s.show_mobile(&format!("npc/{id}"), MobileKind::Body(body), id as u32 + 1, true);
    }

    for id in 0..150 {
        let mut r = Rng(id + 1);
        let body = cast.player(&mut r, id);
        s.show_mobile(&format!("player/{id}"), MobileKind::Body(body), id + 1, true);
    }

    for id in (0..s.config.spots.len()).step_by(5) {
        let mut r = Rng(id as u32 + 1);
        let frame = cast.frame_of(&mut r, s.config.spots[id].anim);
        let (seed, spot) = (id as u32 + 1, id as u16);
        s.show_mobile(&format!("proj/{id}"), MobileKind::Projectile { id: spot, frame, pitch: r.range(0, 2048) }, seed, false);
        s.show_mobile(&format!("spot/{id}"), MobileKind::Spot { id: spot, frame }, seed, false);
    }

    for n in 0..120 {
        let mut r = Rng(n + 1);
        let mut canvas = backdrop(512, 334);
        if n % 3 == 0 {
            canvas.set_clip(0, 0, 400, 250);
        }
        let mouse = (r.range(0, 512), r.range(0, 334));
        let mut picker = Picker { mouse: Some(mouse), picked: Vec::new() };
        let (pitch, yaw) = (r.range(128, 384), r.range(0, 2048));
        let eye = Eye { pitch: Turn::new(pitch), yaw: Turn::new(yaw) };
        let s = &mut s;
        s.renderer.pen.centre(&canvas);
        for i in 0..30 {
            let mut m = Arc::new(s.lit(r.range(0, count as i32) as usize));
            let obj = i % 5 == 4;
            if obj {
                m = s.assets.obj(&s.config, r.range(0, 500) as u16, 1).unwrap();
            }
            let far = if n & 1 == 1 { 150 } else { 1200 };
            let at = [r.range(-far, far), r.range(-100, 800), r.range(-far, far)];
            let yaw = r.range(0, 4) * 512 + r.range(0, 2);
            let posed = Posed { pick_by_bounds: obj, ..(&*m).into() };
            let mut raster = Raster { canvas: &mut canvas, palette: &s.palette, pen: &mut s.renderer.pen };
            s.renderer.scratch.draw_in_world(&mut raster, &mut picker, &posed, yaw, &eye, at, i + 1, 0);
        }
        s.golden.image(&format!("world/{n}"), &canvas);
        s.golden.check(&format!("world/{n}/picked"), std::iter::once(picker.picked.len() as i32).chain(picker.picked));
    }
    s.golden.finish();
}

/// Sessions on different threads share assets and palettes, and each may move its own view.
#[test]
fn shared_types_cross_threads() {
    fn shared<T: Send + Sync>() {}
    fn sent<T: Send>() {}
    shared::<(RenderAssets, Palette, Visibility, Font, Model)>();
    sent::<(Renderer, World)>();
}
