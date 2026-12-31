//! Keeps the scene of a renderer in step with the game of a session.

use crate::{
    Art,
    camera::{Camera, Eye},
};
use lc_cache::{Assets, Layer, Loc, Scene};
use lc_client::{Appearance, Entity, Game, GroundItem, LocChange, MapAnim, Player, Projectile, Session, Target};
use lc_render::{
    Body, BodySpot, Build, Canvas, CarriedLoc, Look, Mobile, MobileKind, Motion, Outfit, Palette, RenderAssets, Renderer, Sprite, Terrain, View, World, load_locs, missing_models,
};
use std::{collections::HashMap, sync::Arc};

/// Typecode of the own player; others go by their index.
const SELF: i32 = 2047 << 14;
const NPC: i32 = 0x2000_0000;

pub(crate) fn player_code(index: u16) -> i32 {
    (index as i32) << 14
}

pub(crate) fn npc_code(index: u16) -> i32 {
    NPC + ((index as i32) << 14)
}

/// A projectile on its way.
#[derive(Debug, Clone, Default)]
struct Flight {
    launched: bool,
    at: [f64; 3],
    speed: [f64; 3],
    fall: f64,
    yaw: i32,
    pitch: i32,
    clock: Clock,
    extent: i32,
}

/// Progress of a sequence.
#[derive(Debug, Clone, Copy, Default)]
struct Clock {
    frame: i32,
    cycle: i32,
}

impl Clock {
    /// Returns whether the sequence went round.
    fn advance(&mut self, assets: &Assets, spot: u16, elapsed: i32) -> bool {
        let config = &assets.config;
        let Some(seq) = config.spots.get(spot as usize).and_then(|s| config.seqs.get(s.anim as usize)).filter(|s| !s.frames.is_empty()) else { return false };
        let mut done = false;
        self.cycle += elapsed;
        while self.cycle > config.delay(seq, self.frame) {
            self.cycle -= config.delay(seq, self.frame) + 1;
            self.frame += 1;
            if self.frame >= seq.frames.len() as i32 {
                self.frame = 0;
                done = true;
            }
        }
        done
    }
}

impl Flight {
    fn aim(&mut self, p: &Projectile, from: [i32; 3], to: [i32; 3], now: i64) {
        let [from, to] = [from, to].map(|p| p.map(|v| v as f64));
        if !self.launched {
            let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
            let share = p.start_distance as f64 / (dx * dx + dz * dz).sqrt();
            self.at = [from[0] + dx * share, from[1], from[2] + dz * share];
        }
        let left = (p.end + 1 - now) as f64;
        self.speed[0] = (to[0] - self.at[0]) / left;
        self.speed[2] = (to[2] - self.at[2]) / left;
        if !self.launched {
            self.speed[1] = -self.level_speed() * (p.angle as f64 * 0.02454369).tan();
        }
        self.fall = (to[1] - self.at[1] - self.speed[1] * left) * 2.0 / (left * left);
    }

    fn level_speed(&self) -> f64 {
        (self.speed[0] * self.speed[0] + self.speed[2] * self.speed[2]).sqrt()
    }

    fn advance(&mut self, elapsed: i32) {
        self.launched = true;
        let time = elapsed as f64;
        self.at[0] += self.speed[0] * time;
        self.at[2] += self.speed[2] * time;
        self.at[1] += self.speed[1] * time + self.fall * 0.5 * time * time;
        self.speed[1] += self.fall * time;
        let angle = |a: f64, b: f64| (a.atan2(b) * 325.949) as i32;
        self.yaw = (angle(self.speed[0], self.speed[2]) + 1024) & 0x7ff;
        self.pitch = angle(self.speed[1], self.level_speed()) & 0x7ff;
    }
}

/// An effect at a fixed place.
#[derive(Debug, Clone, Copy, Default)]
struct Effect {
    clock: Clock,
    done: bool,
    extent: i32,
}

/// What a mobile stands for, to remember its size.
#[derive(Debug, Clone, Copy)]
enum Source {
    Body(i32),
    Flight(usize),
    Effect(usize),
}

/// What drawing needs besides the session.
pub(crate) struct Tools<'a> {
    pub art: &'a Art,
    /// Where the mouse is on the canvas, and where to walk to.
    pub mouse: Option<(i32, i32)>,
    pub click: Option<(i32, i32)>,
    pub renderer: &'a mut Renderer,
    pub palette: &'a Palette,
    pub models: &'a RenderAssets,
    pub random: &'a mut dyn FnMut() -> f64,
}

#[derive(Default)]
pub(crate) struct Stage {
    /// What `world` shows, or will show once the models of `locs` are there.
    scene: Option<Arc<Scene>>,
    locs: Vec<Loc>,
    pub world: Option<World>,
    changes: Vec<LocChange>,
    items: Vec<GroundItem>,
    /// The map of a level, with its symbols. Drawn again when a loc changes.
    pub map: Sprite,
    pub symbols: Vec<(u8, u8, u8)>,
    mapped: Option<u8>,
    /// The tile that a click fell on in the last frame, within the build area.
    pub clicked: Option<(u8, u8)>,
    /// Loc animations up to this cycle have been started.
    moved: i64,
    /// Cycles since the scene was last drawn.
    elapsed: i32,
    pub camera: Camera,
    pub eye: Eye,
    /// Height of players and NPCs without and with effects, by typecode, when last drawn.
    sizes: HashMap<i32, (i32, i32)>,
    flights: Vec<(Projectile, Flight)>,
    effects: Vec<(MapAnim, Effect)>,
    mobiles: Vec<Mobile>,
    sources: Vec<Source>,
}

impl Stage {
    /// Height of a player or NPC, on top of which things are written.
    pub fn height(&self, code: i32) -> i32 {
        self.sizes.get(&code).map_or(200, |s| s.0)
    }

    /// Where something above a point shows on the canvas. Takes 128ths of a world tile.
    pub fn project(&self, game: &Game, (x, z): (i32, i32), above: i32) -> Option<(i32, i32)> {
        let (x, z) = (x - game.base.0 * 128, z - game.base.1 * 128);
        let relief = &self.world.as_ref()?.relief;
        let inside = |v: i32| (128..=13056).contains(&v);
        if !inside(x) || !inside(z) {
            return None;
        }
        // Points beyond the left edge count as invisible, as in the original.
        self.eye.project([x, relief.height_at(x, z, game.level) - above, z]).filter(|p| p.0 > -1)
    }

    /// Draws the scene. Returns false while it is still being loaded, and then leaves the canvas be.
    pub fn draw(&mut self, canvas: &mut Canvas, session: &Session, tools: &mut Tools, elapsed: i32) -> bool {
        self.elapsed = (self.elapsed + elapsed).min(500);
        if !self.prepare(session, tools) {
            return false;
        }
        let elapsed = std::mem::take(&mut self.elapsed);
        let Some(mut world) = self.world.take() else { return false };
        let game = session.game();
        self.populate(&world, session, elapsed);
        for _ in 0..elapsed {
            self.camera.step(game, &world.relief, tools.random);
        }
        let (eye, top_level) = self.camera.eye(game, &world.relief, tools.random);
        self.eye = eye;
        let view = View {
            camera: eye.at,
            pitch: eye.pitch,
            yaw: eye.yaw,
            top_level,
            level: game.level,
            mouse: tools.mouse,
            click: tools.click,
            cycle: session.cycle() as i32,
            varps: &game.varps,
        };
        self.clicked = tools.renderer.draw_world(canvas, tools.palette, tools.models, &session.assets().config, &mut world, &view, &mut self.mobiles);
        tools.renderer.pen.animate_textures(elapsed as u32, tools.palette);
        self.world = Some(world);
        for (mobile, source) in self.mobiles.iter().zip(&self.sources) {
            match *source {
                Source::Body(code) => drop(self.sizes.insert(code, (mobile.height, mobile.extent))),
                Source::Flight(i) => self.flights[i].1.extent = mobile.extent,
                Source::Effect(i) => self.effects[i].1.extent = mobile.extent,
            }
        }
        true
    }

    /// Builds the scene if it is new, and changes in it what the server changed.
    fn prepare(&mut self, session: &Session, tools: &mut Tools) -> bool {
        let (game, config) = (session.game(), &session.assets().config);
        let Some(scene) = &game.scene else { return false };
        if !self.scene.as_ref().is_some_and(|s| Arc::ptr_eq(s, scene)) {
            *self = Stage { camera: std::mem::take(&mut self.camera), elapsed: self.elapsed, scene: Some(scene.clone()), locs: load_locs(scene.base, &scene.sources), ..Stage::default() };
        }
        let mut build = Build { assets: tools.models, config, cycle: session.cycle() as i32, random: tools.random };
        if self.world.is_none() {
            let missing = missing_models(tools.models, config, &self.locs);
            if !missing.is_empty() {
                // Asking for a model that is not there yet puts it on the list of wanted ones.
                missing.into_iter().for_each(|id| drop(tools.models.model(id)));
                return false;
            }
            self.world = Some(World::build(&mut build, Terrain::load(scene.base, &scene.sources), &std::mem::take(&mut self.locs), None));
        }
        let Some(world) = &mut self.world else { return false };
        let local = |level: u8, x: i32, z: i32| {
            let tile = |v: i32| u8::try_from(v).ok().filter(|&v| v < 104);
            Some((level, tile(x - scene.base.0)?, tile(z - scene.base.1)?))
        };

        let mut refresh = false;
        let shown = || game.loc_changes.iter().filter(|c| c.is_applied());
        if !self.changes.iter().eq(shown()) {
            let place = |c: &LocChange| (c.level, c.x, c.z, c.layer);
            for old in self.changes.iter().filter(|old| !shown().any(|c| place(c) == place(old))) {
                if let Some(tile) = local(old.level, old.x, old.z) {
                    let original = scene.loc_at(tile.0, tile.1, tile.2, old.layer).map(|l| (l.id, l.shape, l.angle));
                    world.change_loc(&mut build, tile, old.layer, original);
                }
            }
            for new in shown().filter(|c| !self.changes.contains(c)) {
                if let Some(tile) = local(new.level, new.x, new.z) {
                    world.change_loc(&mut build, tile, new.layer, new.loc);
                }
            }
            self.changes = shown().copied().collect();
            self.mapped = None;
            refresh = true;
        }

        // Items lie on top of tables, so they also depend on locs.
        if refresh || self.items != game.ground_items {
            let mut piles: HashMap<_, Vec<(u16, i32)>> = HashMap::new();
            for old in &self.items {
                piles.entry((old.level, old.x, old.z)).or_default();
            }
            for item in &game.ground_items {
                piles.entry((item.level, item.x, item.z)).or_default().push((item.id, item.count));
            }
            for ((level, x, z), mut pile) in piles {
                if let Some(tile) = local(level, x, z) {
                    world.set_objs(config, tile, &mut pile);
                }
            }
            self.items.clone_from(&game.ground_items);
        }

        for m in game.loc_motions.iter().filter(|m| m.start > self.moved) {
            if let Some(tile) = local(m.level, m.x, m.z) {
                world.animate_loc(&mut build, tile, Layer::of_shape(m.shape), m.shape, m.angle, m.anim);
            }
        }
        self.moved = game.loc_motions.last().map_or(self.moved, |m| self.moved.max(m.start));

        if self.mapped != Some(game.level) {
            self.map = world.draw_map(tools.palette, config, game.level, &tools.art.map_scenes);
            self.symbols = world.map_functions(config, game.level);
            self.mapped = Some(game.level);
        }
        true
    }

    /// Lists everything that moves, in the order of the original.
    fn populate(&mut self, world: &World, session: &Session, elapsed: i32) {
        let (game, assets, now) = (session.game(), session.assets(), session.cycle());
        let base = (game.base.0 * 128, game.base.1 * 128);
        let ground = |x: i32, z: i32| world.relief.height_at(x, z, game.level);
        self.mobiles.clear();
        self.sources.clear();
        let (sizes, mobiles, sources) = (&self.sizes, &mut self.mobiles, &mut self.sources);
        let mut stand = |code: i32, e: &Entity, look: Look, still: bool, carried: Option<CarriedLoc>| {
            let (x, z) = (e.motion().fine.0 - base.0, e.motion().fine.1 - base.1);
            let motion = Motion {
                anim: e.anim,
                anim_frame: e.motion().anim_frame,
                anim_delay: e.motion().anim_delay,
                move_anim: e.motion().move_anim,
                move_anim_frame: e.motion().move_anim_frame,
                ready_anim: e.motion().anims.ready,
            };
            let spot = e.spotanim.as_deref().filter(|s| s.frame != -1).map(|s| BodySpot { id: s.id, frame: s.frame, height: s.height });
            let body = Body { look, motion, spot, carried, still, reaches: e.motion().needs_forward_padding };
            let (height, extent) = sizes.get(&code).copied().unwrap_or((200, 1000));
            mobiles.push(Mobile { x, y: ground(x, z), z, yaw: e.motion().yaw, typecode: code, height, extent, ..Mobile::new(MobileKind::Body(body)) });
            sources.push(Source::Body(code));
        };
        let look = |a: &Appearance| match a.transmog {
            Some(npc) => Look::Disguise(npc),
            None => Look::Player(Outfit { gender: a.gender, worn: a.worn, colours: a.colours }),
        };
        let carried = |p: &Player| {
            let c = p.carried.as_deref().filter(|c| (c.start..c.stop).contains(&now))?;
            let kind = assets.config.locs.get(c.loc as usize)?;
            let (x, z) = (c.tile.0 - game.base.0, c.tile.1 - game.base.1);
            if !(0..104).contains(&x) || !(0..104).contains(&z) {
                return None;
            }
            let (width, length) = if c.angle & 1 == 1 { (kind.length, kind.width) } else { (kind.width, kind.length) };
            let (fx, fz) = (x * 128 + width as i32 * 64, z * 128 + length as i32 * 64);
            let level = game.level.min(3) as usize;
            let local = |t: (i32, i32)| (t.0 - game.base.0, t.1 - game.base.1);
            Some(CarriedLoc {
                id: c.loc,
                shape: c.shape,
                angle: c.angle,
                corners: [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(dx, dz)| world.relief.heights.get(level, x + dx, z + dz)),
                at: [fx, ground(fx, fz), fz],
                facing: p.entity.motion().dst_yaw,
                min_tile: local(c.min),
                max_tile: local(c.max),
            })
        };
        let npcs = |on_top: bool| {
            let config = &assets.config;
            game.npcs.iter().filter(move |n| config.npcs.get(n.kind as usize).is_some_and(|k| k.alwaysontop == on_top))
        };

        if let Some(a) = &game.me.appearance {
            stand(SELF, &game.me.entity, look(a), false, carried(&game.me));
        }
        for n in npcs(true) {
            stand(npc_code(n.index), &n.entity, Look::Npc(n.kind), false, None);
        }
        let crowd = game.players.len() > 200;
        for p in &game.players {
            if let Some(a) = &p.appearance {
                let carried = carried(p);
                let still = crowd && p.entity.motion().move_anim == p.entity.motion().anims.ready && carried.is_none();
                stand(player_code(p.index), &p.entity, look(a), still, carried);
            }
        }
        for n in npcs(false) {
            stand(npc_code(n.index), &n.entity, Look::Npc(n.kind), false, None);
        }

        let tile = |(x, z): (i32, i32), above: i32| {
            let (x, z) = ((x - game.base.0) * 128 + 64, (z - game.base.1) * 128 + 64);
            [x, ground(x, z) - above, z]
        };
        self.flights.retain(|(p, _)| game.projectiles.contains(p));
        for p in &game.projectiles {
            if !self.flights.iter().any(|(known, _)| known == p) {
                let mut flight = Flight { extent: 1000, ..Flight::default() };
                flight.aim(p, tile(p.from, p.start_height), tile(p.to, p.end_height), p.start);
                self.flights.push((*p, flight));
            }
        }
        for (i, (p, flight)) in self.flights.iter_mut().enumerate() {
            if p.level != game.level || !(p.start..=p.end).contains(&now) {
                continue;
            }
            let target = match p.target {
                0 => None,
                npc @ 1.. => Some(Target::Npc((npc - 1) as u16)),
                player => Some(Target::Player((-player - 1) as u16)),
            };
            let fine = target.and_then(|t| match t {
                Target::Npc(i) => game.npc(i).map(|n| n.entity.motion().fine),
                Target::Player(i) => game.player(i).map(|p| p.entity.motion().fine),
            });
            if let Some((x, z)) = fine.map(|f| (f.0 - base.0, f.1 - base.1)).filter(|p| (0..13312).contains(&p.0) && (0..13312).contains(&p.1)) {
                flight.aim(p, tile(p.from, p.start_height), [x, ground(x, z) - p.end_height, z], now);
            }
            flight.advance(elapsed);
            flight.clock.advance(assets, p.spotanim, elapsed);
            let kind = MobileKind::Projectile { id: p.spotanim, frame: flight.clock.frame, pitch: flight.pitch };
            let [x, y, z] = flight.at.map(|v| v as i32);
            mobiles.push(Mobile { x, y, z, yaw: flight.yaw, extent: flight.extent, ..Mobile::new(kind) });
            sources.push(Source::Flight(i));
        }

        self.effects.retain(|(a, _)| game.map_anims.contains(a));
        for a in &game.map_anims {
            if !self.effects.iter().any(|(known, _)| known == a) {
                self.effects.push((*a, Effect { extent: 1000, ..Effect::default() }));
            }
        }
        for (i, (a, effect)) in self.effects.iter_mut().enumerate() {
            if effect.done || a.level != game.level || now < a.start {
                continue;
            }
            effect.done = effect.clock.advance(assets, a.spotanim, elapsed);
            if !effect.done {
                let [x, y, z] = tile(a.tile, a.height);
                mobiles.push(Mobile { x, y, z, extent: effect.extent, ..Mobile::new(MobileKind::Spot { id: a.spotanim, frame: effect.clock.frame }) });
                sources.push(Source::Effect(i));
            }
        }
        if self.sizes.len() > 4096 {
            self.sizes.clear();
        }
    }
}
