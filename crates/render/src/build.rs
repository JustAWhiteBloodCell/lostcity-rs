//! Making a scene out of a map: placing locs, colouring and lighting the ground, sharing light
//! between neighbouring models, and finding the large surfaces that hide things.

use crate::assets::{LOC_LIGHT, RenderAssets};
use crate::map::{Floor, FloorPaint};
use crate::ground::{FloorColour, Ground, QuickGround, Surface, pack_hsl};
use crate::model::{HIDDEN, Model};
use crate::occlude::{Occluder, Plane};
use crate::tables::div;
use crate::terrain::{Grid, LEVELS, Terrain, is_tile, read_locs};
use crate::world::{Build, LocModel, Placement, SpriteModel, World};
use lc_cache::config::Configs;
use lc_cache::{Loc, MapSource, SIZE};
use std::sync::Arc;

const END: i32 = SIZE as i32;

/// Tiles with a wall along x or along z, or a roof or floor, all of which can hide things. There are
/// three bits for each highest level drawn, because that decides which levels count.
type Solid = Grid<u16>;
const WALL_X: u16 = 0o1111;
const WALL_Z: u16 = 0o2222;
const FLOOR: u16 = 0o4444;

/// Reads the locs of all map squares around a build area whose south-west tile is `base`.
pub fn load_locs(base: (i32, i32), sources: &[MapSource]) -> Vec<Loc> {
    let mut locs = Vec::new();
    for source in sources {
        if let Some(data) = &source.locs {
            read_locs(data, (source.x * 64 - base.0, source.z * 64 - base.1), &mut locs);
        }
    }
    locs
}

/// The models of these locs that are yet to be added. A scene built before that lacks those locs.
pub fn missing_models(assets: &RenderAssets, config: &Configs, locs: &[Loc]) -> Vec<u16> {
    let mut ids: Vec<u16> = locs.iter().map(|l| l.id).collect();
    ids.sort_unstable();
    ids.dedup();
    let kinds = ids.iter().filter_map(|&id| config.locs.get(id as usize));
    let mut models: Vec<u16> = kinds.flat_map(|k| k.models.iter().map(|m| m.0)).filter(|&m| !assets.has_model(m)).collect();
    models.sort_unstable();
    models.dedup();
    models
}

impl World {
    /// The level to pass as `only` to [`Self::build`]: that of the player in low detail, except in
    /// a dungeon that needs all of them.
    pub fn only_level(low_detail: bool, level: u8, sources: &[MapSource]) -> Option<u8> {
        let whole = |s: &MapSource| s.x == 33 && (71..=73).contains(&s.z);
        (low_detail && !sources.iter().any(whole)).then_some(level)
    }

    /// Builds a scene. `locs` are at the levels that map files store. With `only`, everything but
    /// one level is left out, along with details; the original does that when low on memory.
    pub fn build(build: &mut Build, mut terrain: Terrain, locs: &[Loc], only: Option<u8>) -> World {
        let mut world = World::empty(terrain.relief.clone(), only);
        let mut solid = Solid::new(0);
        let mut unlit = Vec::new();
        for loc in locs {
            world.place_new(build, &mut terrain, &mut solid, &mut unlit, loc);
        }
        for level in 0..LEVELS {
            world.lay_ground(build.config, &terrain, &mut solid, level);
        }
        ShareLight { world: &mut world, models: unlit, marks: Default::default(), tick: 0 }.run();
        for x in 0..END {
            for z in 0..END {
                if world.relief.is_bridge(x, z) {
                    world.lower(x, z);
                }
            }
        }
        world.find_occluders(solid);
        world
    }

    fn place_new(&mut self, build: &mut Build, terrain: &mut Terrain, solid: &mut Solid, unlit: &mut Vec<Model>, loc: &Loc) {
        let Loc { id, level, shape, angle, .. } = *loc;
        let (level, x, z) = (level as usize, loc.x as i32, loc.z as i32);
        let Some(kind) = build.config.locs.get(id as usize) else { return };
        if level >= LEVELS || !is_tile(x, z) || self.relief.skipped(self.only, level, x, z) {
            return;
        }
        if shape == 22 && self.only.is_some() && !kind.active && !kind.forcedecor {
            return;
        }
        let corners = self.relief.corners(level, x, z);
        let placed = self.place(build, Placement { level, x, z, id, shape, angle, corners }, &mut Some(unlit));

        let mut shade = |x: i32, z: i32| *terrain.shadow.at(level, x, z) = 50;
        // The tile corners from the north-west on, clockwise.
        let around = [(x, z + 1), (x + 1, z + 1), (x + 1, z), (x, z)];
        let turn = angle as usize & 3;
        match shape {
            10 | 11 => {
                let model = if placed && kind.shadow { build.assets.loc(build.config, id, 10, angle, -1) } else { None };
                if let Some(model) = model {
                    let (width, length) = if turn & 1 == 1 { (kind.length, kind.width) } else { (kind.width, kind.length) };
                    let dark = (model.bounds.radius / 4).min(30) as u8;
                    for x in x..=x + width as i32 {
                        for z in z..=z + length as i32 {
                            let shadow = terrain.shadow.at(level, x, z);
                            *shadow = dark.max(*shadow);
                        }
                    }
                }
            }
            12 | 14..=17 if level > 0 => *solid.at(level, x, z) |= FLOOR,
            0 if kind.shadow => [around[(turn + 3) & 3], around[turn]].into_iter().for_each(|(x, z)| shade(x, z)),
            1 | 3 if kind.shadow => shade(around[turn].0, around[turn].1),
            _ => {}
        }
        if matches!(shape, 0 | 2) {
            if kind.occlude {
                for side in [turn, (turn + 1) & 3].into_iter().take(if shape == 2 { 2 } else { 1 }) {
                    let (x, z, wall) = [(x, z, WALL_X), (x, z + 1, WALL_Z), (x + 1, z, WALL_X), (x, z, WALL_Z)][side];
                    *solid.at(level, x, z) |= wall;
                }
            }
            if kind.wallwidth != 16
                && let Some(decor) = self.square(level, x, z).and_then(|s| s.decor.as_mut())
            {
                let closer = |v: i32| v * kind.wallwidth / 16;
                decor.offset = (closer(decor.offset.0), closer(decor.offset.1));
            }
        }
    }

    /// Colours the ground of a level, blending each tile with those within five tiles.
    fn lay_ground(&mut self, config: &Configs, terrain: &Terrain, solid: &mut Solid, level: usize) {
        let light = light_map(terrain, level);
        let floor = |id: u8| (id > 0).then(|| config.flos.get(id as usize - 1)).flatten();
        let colours: Vec<FloorColour> = config.flos.iter().map(|f| FloorColour::new(f.colour)).collect();
        // Sums of hue, saturation, lightness, chroma and count along x, for each z.
        let mut rows = [[0i32; 5]; SIZE];
        for x in -5..END + 5 {
            for (edge, sign) in [(x + 5, 1), (x - 5, -1)] {
                if !(0..END).contains(&edge) {
                    continue;
                }
                for (z, row) in (0..).zip(&mut rows) {
                    let under = terrain.underlay.get(level, edge, z);
                    if let Some(c) = (under as usize).checked_sub(1).and_then(|i| colours.get(i)) {
                        let add = [c.weighted_hue, c.saturation, c.lightness, c.chroma, 1];
                        row.iter_mut().zip(add).for_each(|(sum, v)| *sum += sign * v);
                    }
                }
            }
            if !(1..END - 1).contains(&x) {
                continue;
            }
            let mut sum = [0i32; 5];
            for z in -5..END - 1 {
                for (edge, sign) in [(z + 5, 1), (z - 5, -1)] {
                    if let Some(row) = usize::try_from(edge).ok().and_then(|e| rows.get(e)) {
                        sum.iter_mut().zip(row).for_each(|(sum, v)| *sum += sign * v);
                    }
                }
                if z < 1 || self.relief.skipped(self.only, level, x, z) {
                    continue;
                }
                let (under, over) = (terrain.underlay.get(level, x, z), terrain.overlay.get(level, x, z));
                if under == 0 && over == 0 {
                    continue;
                }
                let heights = self.relief.corners(level, x, z);
                let light = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(dx, dz)| light[(x + dx) as usize][(z + dz) as usize]);
                let [hue, saturation, lightness, chroma, count] = sum;
                let (mut underlay, mut under_paint) = (Surface::Nothing, FloorPaint::None);
                if under != 0 {
                    let (hue, saturation, lightness) = (div(hue * 256, chroma), div(saturation, count), div(lightness, count));
                    underlay = Surface::Colour(pack_hsl(hue, saturation, lightness));
                    under_paint = FloorPaint::new(Surface::Colour(pack_hsl(hue & 0xff, saturation, lightness)));
                }
                let shape = terrain.shape.get(level, x, z);
                let flat = heights.iter().all(|&h| h == heights[0]);
                if level > 0 && flat && (under != 0 || shape == 0) && floor(over).is_none_or(|f| f.occlude) {
                    *solid.at(level, x, z) |= FLOOR;
                }

                let below = light.map(|l| underlay.lit(l));
                let square = self.add_column(level, x, z);
                if over == 0 {
                    // The original never treats plain ground as flat, but that only matters to textures.
                    square.quick = Some(QuickGround::new(heights, below, None));
                    square.floor = Floor::whole(under_paint);
                    continue;
                }
                let overlay = floor(over).map_or(Surface::Nothing, Surface::overlay);
                let over_paint = floor(over).map_or(FloorPaint::None, FloorPaint::overlay);
                let above = light.map(|l| overlay.lit(l));
                if shape == 0 {
                    square.quick = Some(QuickGround::new(heights, above, overlay.texture()));
                    square.floor = Floor::whole(over_paint);
                } else {
                    let rotation = terrain.rotation.get(level, x, z);
                    square.ground = Some(Box::new(Ground::new(x, z, shape + 1, rotation, heights, below, above, overlay.texture())));
                    square.floor = Floor::divided(shape + 1, rotation, under_paint, over_paint);
                }
            }
        }
        for x in 1..END - 1 {
            for z in 1..END - 1 {
                let from = self.relief.drawn_from(level, x, z);
                if let Some(square) = self.square(level, x, z) {
                    square.drawn_from = from;
                }
            }
        }
    }

    fn find_occluders(&mut self, mut solid: Solid) {
        let heights = &self.relief.heights;
        for (top, occluders) in self.occluders.iter_mut().enumerate() {
            let (wall_x, wall_z, floor) = ((WALL_X & 7) << (3 * top), (WALL_Z & 7) << (3 * top), (FLOOR & 7) << (3 * top));
            for level in 0..=top {
                for z in 0..=END {
                    for x in 0..=END {
                        let bits = solid.get(level, x, z);
                        for (bit, plane, (dx, dz)) in [(wall_x, Plane::X, (0, 1)), (wall_z, Plane::Z, (1, 0))] {
                            if bits & bit == 0 {
                                continue;
                            }
                            // As long as possible first, then as high as possible.
                            let on = |level: usize, i: i32| {
                                let (x, z) = (x + dx * i, z + dz * i);
                                x.min(z) >= 0 && x.max(z) <= END && solid.get(level, x, z) & bit != 0
                            };
                            let (first, last) = widen(0, 0, |i| on(level, i));
                            let row = |level: usize| (first..=last).all(|i| on(level, i));
                            let (mut low, mut high) = (level, level);
                            while low > 0 && row(low - 1) {
                                low -= 1;
                            }
                            while high < top && row(high + 1) {
                                high += 1;
                            }
                            if (high + 1 - low) as i32 * (last + 1 - first) < 8 {
                                continue;
                            }
                            let (x0, z0) = (x + dx * first, z + dz * first);
                            occluders.push(Occluder {
                                plane,
                                min: [x0 * 128, heights.get(high, x0, z0) - 240, z0 * 128],
                                max: [(x + dx * (last + 1)) * 128, heights.get(low, x0, z0), (z + dz * (last + 1)) * 128],
                            });
                            for level in low..=high {
                                (first..=last).for_each(|i| *solid.at(level, x + dx * i, z + dz * i) &= !bit);
                            }
                        }
                        if bits & floor != 0 {
                            let on = |x: i32, z: i32| x.min(z) >= 0 && x.max(z) <= END && solid.get(level, x, z) & floor != 0;
                            let (z0, z1) = widen(z, z, |z| on(x, z));
                            let (x0, x1) = widen(x, x, |x| (z0..=z1).all(|z| on(x, z)));
                            if (x1 + 1 - x0) * (z1 + 1 - z0) < 4 {
                                continue;
                            }
                            let y = heights.get(level, x0, z0);
                            occluders.push(Occluder {
                                plane: Plane::Y,
                                min: [x0 * 128, y, z0 * 128],
                                max: [(x1 + 1) * 128, y, (z1 + 1) * 128],
                            });
                            for x in x0..=x1 {
                                (z0..=z1).for_each(|z| *solid.at(level, x, z) &= !floor);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Extends a range both ways for as long as `on` holds.
fn widen(mut first: i32, mut last: i32, on: impl Fn(i32) -> bool) -> (i32, i32) {
    while on(first - 1) {
        first -= 1;
    }
    while on(last + 1) {
        last += 1;
    }
    (first, last)
}

/// Light at the tile corners of a level, from its slopes and what casts shadows there.
fn light_map(terrain: &Terrain, level: usize) -> Box<[[i32; SIZE]; SIZE]> {
    let mut light = Box::new([[0; SIZE]; SIZE]);
    let from = [-50, -10, -50];
    let scale = (768 * ((50f64 * 50.0 * 2.0 + 100.0).sqrt() as i32)) >> 8;
    for x in 1..END - 1 {
        for z in 1..END - 1 {
            let height = |dx: i32, dz: i32| terrain.relief.heights.get(level, x + dx, z + dz);
            let (dx, dz) = (height(1, 0) - height(-1, 0), height(0, 1) - height(0, -1));
            let length = ((dx as f64 * dx as f64 + 65536.0 + dz as f64 * dz as f64).sqrt()) as i32;
            let normal = [(dx << 8) / length, 65536 / length, (dz << 8) / length];
            let lit = 96 + (0..3).map(|i| from[i] * normal[i]).sum::<i32>() / scale;
            let shadow = |dx: i32, dz: i32| terrain.shadow.get(level, x + dx, z + dz) as i32;
            let shade = (shadow(-1, 0) >> 2) + (shadow(1, 0) >> 3) + (shadow(0, -1) >> 2) + (shadow(0, 1) >> 3) + (shadow(0, 0) >> 1);
            light[x as usize][z as usize] = lit - shade;
        }
    }
    light
}

/// Lights models that share light with their neighbours: normals of vertices at the same place are
/// added up, which hides the seams, and faces between two models that fit together are dropped.
struct ShareLight<'a> {
    world: &'a mut World,
    models: Vec<Model>,
    /// Vertices merged in the current pair.
    marks: [Vec<u32>; 2],
    tick: u32,
}

impl ShareLight<'_> {
    fn run(mut self) {
        for level in 0..LEVELS {
            for x in 0..END {
                for z in 0..END {
                    if let Some(index) = self.world.index(level, x, z) {
                        self.square(index, level, x, z);
                    }
                }
            }
        }
    }

    fn square(&mut self, index: usize, level: usize, x: i32, z: i32) {
        let unlit = |model: Option<&LocModel>| if let Some(LocModel::Unlit(i)) = model { Some(*i) } else { None };
        if let Some(wall) = &self.world.squares[index].wall {
            let [first, second] = [0, 1].map(|i| unlit(wall.models[i].as_ref()));
            if let Some(first) = first {
                self.around(level, (x, z), (1, 1), first);
                if let Some(second) = second {
                    self.around(level, (x, z), (1, 1), second);
                    self.merge(first, second, [0; 3], false);
                }
            }
            for (i, model) in [first, second].into_iter().enumerate() {
                if let Some(model) = model {
                    // A second half without a first one stays as it is.
                    let lit = if first.is_some() { self.light(model) } else { self.take(model) };
                    if let Some(wall) = &mut self.world.squares[index].wall {
                        wall.models[i] = Some(lit);
                    }
                }
            }
        }
        for i in 0..self.world.squares[index].sprites().len() {
            let id = self.world.squares[index].sprites[i] as usize;
            let sprite = &self.world.sprites[id];
            let SpriteModel::Loc(LocModel::Unlit(model)) = sprite.model else { continue };
            let size = ((sprite.max.0 - sprite.min.0) as i32 + 1, (sprite.max.1 - sprite.min.1) as i32 + 1);
            self.around(level, (x, z), size, model);
            self.world.sprites[id].model = SpriteModel::Loc(self.light(model));
        }
        if let Some(model) = self.world.squares[index].floor_decor.as_ref().and_then(|d| unlit(Some(&d.model))) {
            for (dx, dz) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                let other = self.world.square(level, x + dx, z + dz).and_then(|s| s.floor_decor.as_ref());
                if let Some(other) = other.and_then(|d| unlit(Some(&d.model))) {
                    self.merge(model, other, [dx * 128, 0, dz * 128], true);
                }
            }
            let lit = self.light(model);
            if let Some(decor) = &mut self.world.squares[index].floor_decor {
                decor.model = lit;
            }
        }
        if let Some(decor) = &mut self.world.squares[index].decor
            && let LocModel::Unlit(model) = decor.model
        {
            // The original forgets about these, so they stay without smooth light.
            decor.model = LocModel::Still(Arc::new(std::mem::take(&mut self.models[model])));
        }
    }

    fn take(&mut self, model: usize) -> LocModel {
        LocModel::Still(Arc::new(std::mem::take(&mut self.models[model])))
    }

    fn light(&mut self, model: usize) -> LocModel {
        self.models[model].apply_light(LOC_LIGHT);
        self.take(model)
    }

    /// Merges with walls and free-standing locs on this level and the one above.
    fn around(&mut self, level: usize, (x0, z0): (i32, i32), (width, length): (i32, i32), model: usize) {
        let height = |world: &World, level: usize, x: i32, z: i32| world.relief.corners(level, x, z).iter().sum::<i32>() / 4;
        let (x1, z1) = (x0 + width, z0 + length);
        for (up, first_x) in [(0, x0), (1, x0 - 1)] {
            let same = up == 0;
            for x in first_x..=x1 {
                for z in z0 - 1..=z1 {
                    // On the same level only those that were not lit before this one.
                    if same && x < x1 && z < z1 && (z >= z0 || x == x0) || level + up >= LEVELS {
                        continue;
                    }
                    let Some(index) = self.world.index(level + up, x, z) else { continue };
                    let square = &self.world.squares[index];
                    let mut others = [None; 7];
                    let dy = height(self.world, level + up, x, z) - height(self.world, level, x0, z0);
                    let centre = |x: i32, z: i32, w: i32, l: i32| {
                        [(x - x0) * 128 + (w - width) * 64, dy, (z - z0) * 128 + (l - length) * 64]
                    };
                    if let Some(wall) = &square.wall {
                        for (other, model) in others.iter_mut().zip(&wall.models) {
                            if let Some(LocModel::Unlit(i)) = model {
                                *other = Some((*i, centre(x, z, 1, 1)));
                            }
                        }
                    }
                    for (other, &s) in others[2..].iter_mut().zip(square.sprites()) {
                        let sprite = &self.world.sprites[s as usize];
                        if let SpriteModel::Loc(LocModel::Unlit(i)) = sprite.model {
                            let ((ax, az), (bx, bz)) = (sprite.min, sprite.max);
                            let size = ((bx - ax) as i32 + 1, (bz - az) as i32 + 1);
                            *other = Some((i, centre(ax as i32, az as i32, size.0, size.1)));
                        }
                    }
                    for (other, offset) in others.into_iter().flatten() {
                        self.merge(model, other, offset, same);
                    }
                }
            }
        }
    }

    /// Adds up the normals where two models touch. `offset` is where the second is relative to the
    /// first.
    fn merge(&mut self, a: usize, b: usize, offset: [i32; 3], drop_faces: bool) {
        let Ok([a, b]) = self.models.get_disjoint_mut([a, b]) else { return };
        let (Some(own_a), Some(own_b)) = (a.own_normals.clone(), b.own_normals.clone()) else { return };
        let apart = |a: (i32, i32), b: (i32, i32), offset: i32| a.0 - offset > b.1 || a.1 - offset < b.0;
        let height = |m: &Model| (-m.bounds.above, m.bounds.below);
        if apart(a.bounds.x, b.bounds.x, offset[0])
            || apart(a.bounds.z, b.bounds.z, offset[2])
            || apart(height(a), height(b), offset[1])
        {
            return;
        }
        self.tick += 1;
        for (marks, model) in self.marks.iter_mut().zip([&*a, &*b]) {
            if marks.len() < model.x.len() {
                marks.resize(model.x.len(), 0);
            }
        }
        let (bounds, mut merged) = (b.bounds, 0);
        for (i, own) in own_a.iter().enumerate() {
            let (x, y, z) = (a.x[i] - offset[0], a.y[i] - offset[1], a.z[i] - offset[2]);
            if own.count == 0 || y > bounds.below || y < -bounds.above || x < bounds.x.0 || x > bounds.x.1 || z < bounds.z.0 || z > bounds.z.1 {
                continue;
            }
            for (j, &other_x) in b.x.iter().enumerate() {
                if other_x != x || b.z[j] != z || b.y[j] != y || own_b[j].count == 0 {
                    continue;
                }
                for (to, from) in [(&mut a.normals[i], own_b[j]), (&mut b.normals[j], *own)] {
                    to.sum.iter_mut().zip(from.sum).for_each(|(sum, v)| *sum += v);
                    to.count += from.count;
                }
                merged += 1;
                self.marks[0][i] = self.tick;
                self.marks[1][j] = self.tick;
            }
        }
        if merged < 3 || !drop_faces {
            return;
        }
        for (marks, model) in self.marks.iter().zip([a, b]) {
            let gone = |corners: &[u16; 3]| corners.iter().all(|&v| marks[v as usize] == self.tick);
            if model.faces.iter().any(gone) {
                let types = Arc::make_mut(model.types.get_or_insert_with(|| Arc::new(vec![0; model.faces.len()])));
                types.iter_mut().zip(&*model.faces).filter(|(_, f)| gone(f)).for_each(|(kind, _)| *kind = HIDDEN);
            }
        }
    }
}

