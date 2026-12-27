//! Drawing a scene from back to front.
//!
//! Tiles are visited from the edges of the view towards the camera. Things that cover several tiles
//! make that a puzzle: one is drawn once all its tiles have ground, and until then the tiles in front
//! of it have to wait. The visiting order decides ties, so it follows the original exactly.

use crate::assets::RenderAssets;
use crate::draw::{Eye, ModelScratch, Picker, Posed};
use crate::ground::{Ground, NO_COLOUR, QuickGround, average_colour, shaded_average};
use crate::mobile::{Mobile, Poser};
use crate::occlude::{Occlusion, REACH, View};
use crate::raster::{Raster, TexturePlane, Triangle};
use crate::replay::key;
use crate::world::{Decor, LocModel, ObjPile, SpriteModel, World, side};
use lc_cache::config::Configs;
use lc_cache::SIZE;
use std::sync::Arc;

const END: i32 = SIZE as i32;

/// Tables by which way a tile lies from the camera: west to east, plus three for each step from
/// north to south. First the wall edges and corners that face away from the camera, which are drawn
/// before what stands on the tile.
const BACK: [u8; 9] = [19, 55, 38, 155, 255, 110, 137, 205, 76];
/// Walls that things on the tile can be on either side of.
const ACROSS: [u8; 9] = [160, 192, 80, 96, 0, 144, 80, 48, 160];
/// Walls that face the camera, drawn last.
const FRONT: [u8; 9] = [76, 8, 137, 4, 0, 1, 38, 2, 19];
/// For diagonal corners 16, 32, 64 and 128: the sides they join, and which of those are behind.
const DIAGONAL: [(u8, [u8; 9]); 4] = [
    (3, [0, 0, 2, 0, 0, 2, 1, 1, 0]),
    (6, [2, 0, 0, 2, 0, 0, 0, 4, 4]),
    (12, [0, 4, 4, 8, 0, 0, 8, 0, 0]),
    (9, [1, 1, 0, 0, 0, 8, 0, 0, 8]),
];
/// Where decor goes on the near and the far side of a diagonal wall, by its angle.
const DECOR_NEAR: [(i32, i32); 4] = [(53, -53), (-53, -53), (-53, 53), (53, 53)];
const DECOR_FAR: [(i32, i32); 4] = [(-45, 45), (45, 45), (45, -45), (-45, -45)];

/// Working memory that is reused from frame to frame.
#[derive(Default)]
pub(crate) struct WalkScratch {
    pub occlusion: Occlusion,
    queue: Vec<(u32, u32)>,
    crowd: Vec<u32>,
}

/// Draws single things.
pub(crate) struct Painter<'a> {
    pub raster: Raster<'a>,
    pub scratch: &'a mut ModelScratch,
    pub poser: &'a mut Poser,
    pub picker: &'a mut Picker,
    pub assets: &'a RenderAssets,
    pub config: &'a Configs,
    pub cycle: i32,
    pub varps: &'a [i32],
    pub camera: [i32; 3],
    pub eye: Eye,
    pub click: Option<(i32, i32)>,
    pub clicked: Option<(u8, u8)>,
}

pub(crate) struct Walk<'a> {
    pub world: &'a mut World,
    pub mobiles: &'a mut [Mobile],
    pub painter: Painter<'a>,
    pub scratch: &'a mut WalkScratch,
    pub view: &'a View,
    pub top_level: u8,
    /// The tile of the camera, and the range of tiles in reach.
    pub gx: i32,
    pub gz: i32,
    pub x: (i32, i32),
    pub z: (i32, i32),
    /// Tiles yet to be finished.
    pub left: usize,
    pub head: usize,
    pub ticket: u32,
}

impl Painter<'_> {
    fn relative(&self, at: [i32; 3]) -> [i32; 3] {
        std::array::from_fn(|i| at[i] - self.camera[i])
    }

    /// Draws a loc at a point relative to the camera.
    fn loc(&mut self, model: &mut LocModel, yaw: i32, at: [i32; 3], typecode: i32) {
        let (model, frame) = match model {
            LocModel::Still(model) => (&*model, 0),
            LocModel::Anim(anim) => {
                let Some((model, frame)) = anim.model(self.assets, self.config, self.cycle, self.varps) else { return };
                (model, frame)
            }
            LocModel::Unlit(_) => return,
        };
        let key = key(&(Arc::as_ptr(model) as usize, at, yaw, typecode, frame));
        if !self.raster.pen.reuse(key, self.picker.mouse) {
            self.scratch.draw_in_world(&mut self.raster, self.picker, &(&**model).into(), yaw, &self.eye, at, typecode, key);
        }
    }

    fn mobile(&mut self, mobile: &mut Mobile, at: [i32; 3]) {
        let (yaw, typecode, key) = (mobile.yaw, mobile.typecode, mobile.key());
        if self.raster.pen.reuse(key, self.picker.mouse) {
            return;
        }
        if let Some(posed) = self.poser.pose(self.assets, self.config, mobile) {
            self.scratch.draw_in_world(&mut self.raster, self.picker, &posed, yaw, &self.eye, at, typecode, key);
        }
    }

    fn objs(&mut self, pile: &mut ObjPile, x: i32, z: i32) {
        let at = self.relative([x * 128 + 64, pile.y - pile.raise, z * 128 + 64]);
        for obj in pile.objs.iter_mut().flatten() {
            if obj.model.is_none() {
                obj.model = self.assets.obj(self.config, obj.id, obj.count);
            }
            if let Some(model) = &obj.model {
                let key = key(&(Arc::as_ptr(model) as usize, at, pile.typecode));
                if !self.raster.pen.reuse(key, self.picker.mouse) {
                    let posed = Posed { pick_by_bounds: true, ..(&**model).into() };
                    self.scratch.draw_in_world(&mut self.raster, self.picker, &posed, 0, &self.eye, at, pile.typecode, key);
                }
            }
        }
    }

    /// Draws decor if it is on one of the `edges`, or on that side of a diagonal wall.
    fn decor(&mut self, decor: &mut Decor, x: i32, z: i32, edges: u8, front: bool) {
        let at = self.relative([x * 128 + 64 + decor.offset.0, decor.y, z * 128 + 64 + decor.offset.1]);
        if decor.kind & edges as u16 != 0 {
            self.loc(&mut decor.model, decor.yaw, at, decor.typecode);
            return;
        }
        if decor.kind & 0x300 == 0 {
            return;
        }
        let angle = decor.yaw & 3;
        let near_x = if matches!(angle, 1 | 2) { -at[0] } else { at[0] };
        let near_z = if matches!(angle, 2 | 3) { -at[2] } else { at[2] };
        let sides = [(0x100, DECOR_NEAR, 256, near_z < near_x), (0x200, DECOR_FAR, 1280, near_z > near_x)];
        for (bit, offsets, turn, behind) in sides {
            if decor.kind & bit != 0 && behind != front {
                let (dx, dz) = offsets[angle as usize];
                self.loc(&mut decor.model, (angle * 512 + turn) & 0x7ff, [at[0] + dx, at[1], at[2] + dz], decor.typecode);
            }
        }
    }

    /// Turns and projects a point. `None` if it is too close.
    #[inline]
    fn project(&self, at: [i32; 3]) -> Option<([i32; 3], (i32, i32))> {
        let [x, y, z] = self.relative(at);
        let (x, z) = self.eye.yaw.apply(x, z);
        let (z, y) = self.eye.pitch.apply(z, y);
        let pen = &self.raster.pen;
        (z >= 50).then(|| ([x, y, z], (pen.origin_x + (x << 9) / z, pen.origin_y + (y << 9) / z)))
    }

    /// Draws a triangle of ground, and notes the tile if it was clicked.
    fn ground_face(&mut self, screen: [(i32, i32); 3], colours: [u16; 3], texture: Option<u8>, tile: (i32, i32), plane: impl FnOnce() -> TexturePlane) {
        let triangle = Triangle { x: screen.map(|p| p.0), y: screen.map(|p| p.1) };
        if !triangle.faces_viewer() {
            return;
        }
        if self.click.is_some_and(|(x, y)| inside(&triangle, x, y)) {
            self.clicked = Some((tile.0 as u8, tile.1 as u8));
        }
        let shade = colours.map(i32::from);
        match texture {
            Some(id) if self.raster.palette.low_detail() => {
                let average = average_colour(id);
                self.raster.gouraud(&triangle, shade.map(|s| shaded_average(average, s)));
            }
            Some(id) => self.raster.textured(&triangle, shade, &plane(), id as usize),
            None if colours[0] != NO_COLOUR => self.raster.gouraud(&triangle, shade),
            None => {}
        }
    }

    /// Draws a tile, unless a corner is too close.
    fn quick_ground(&mut self, ground: &QuickGround, heights: [i32; 4], (x, z): (i32, i32)) -> Option<()> {
        let mut view = [[0; 3]; 4];
        let mut screen = [(0, 0); 4];
        for (i, (dx, dz)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
            (view[i], screen[i]) = self.project([(x + dx) << 7, heights[i], (z + dz) << 7])?;
        }
        self.raster.pen.transparency = 0;
        let [sw, se, _, nw] = view;
        let plane = |origin: usize| if origin == 0 || ground.flat { [sw, se, nw] } else { [view[2], nw, se] };
        for corners in [[2, 3, 1], [0, 1, 3]] {
            let plane = || {
                let [origin, u, v] = plane(corners[0]);
                TexturePlane { origin, u, v }
            };
            self.ground_face(corners.map(|i| screen[i]), corners.map(|i| ground.colours[i]), ground.texture, (x, z), plane);
        }
        Some(())
    }

    fn ground(&mut self, ground: &Ground, tile: (i32, i32)) -> Option<()> {
        let mut view = [[0; 3]; 6];
        let mut screen = [(0, 0); 6];
        for (i, &point) in ground.points.iter().enumerate() {
            (view[i], screen[i]) = self.project(point)?;
        }
        self.raster.pen.transparency = 0;
        for face in &ground.faces {
            let corners = face.corners.map(usize::from);
            let plane = || {
                let [origin, u, v] = (if ground.flat { [0, 1, 3] } else { corners }).map(|i| view[i]);
                TexturePlane { origin, u, v }
            };
            self.ground_face(corners.map(|i| screen[i]), face.colours, face.texture, tile, plane);
        }
        Some(())
    }
}

/// Whether a point is inside a triangle, by the original's overflowing arithmetic.
fn inside(t: &Triangle, x: i32, y: i32) -> bool {
    if !t.box_contains(x, y) {
        return false;
    }
    let cross = |a: usize, b: usize| {
        let left = y.wrapping_sub(t.y[a]).wrapping_mul(t.x[b].wrapping_sub(t.x[a]));
        left.wrapping_sub(x.wrapping_sub(t.x[a]).wrapping_mul(t.y[b].wrapping_sub(t.y[a])))
    };
    let (ab, bc, ca) = (cross(0, 1), cross(1, 2), cross(2, 0));
    ab.wrapping_mul(bc) > 0 && bc.wrapping_mul(ca) > 0
}

impl Walk<'_> {
    pub fn run(&mut self) {
        let base = self.world.only.unwrap_or(0) as usize;
        for level in base..4 {
            for x in self.x.0..self.x.1 {
                let in_view = self.view[(x - self.gx + REACH) as usize];
                for z in self.z.0..self.z.1 {
                    let Some(index) = self.world.index(level, x, z) else { continue };
                    let far_below = || self.world.relief.heights.get(level, x, z) - self.painter.camera[1] >= 2000;
                    let seen = in_view >> (z - self.gz + REACH) & 1 != 0 || far_below();
                    let square = &mut self.world.squares[index];
                    let on = square.drawn_from <= self.top_level && seen;
                    square.to_start = on;
                    square.to_finish = on;
                    if on {
                        square.has_sprites = square.sprite_count > 0;
                        self.left += 1;
                    } else {
                        square.wall_sides = 0;
                    }
                }
            }
        }

        // The second round breaks up knots that the first could not.
        for careful in [true, false] {
            for level in base..4 {
                for dx in -REACH..=0 {
                    for dz in -REACH..=0 {
                        for x in [self.gx + dx, self.gx - dx] {
                            for z in [self.gz + dz, self.gz - dz] {
                                if (self.x.0..self.x.1).contains(&x)
                                    && (self.z.0..self.z.1).contains(&z)
                                    && let Some(index) = self.world.index(level, x, z)
                                    && self.world.squares[index].to_start
                                {
                                    self.fill(index, careful);
                                }
                            }
                        }
                        if self.left == 0 {
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Puts a square at the end of the queue, taking it out of its earlier place if it has one.
    fn push(&mut self, index: usize) {
        self.ticket += 1;
        self.world.squares[index].ticket = self.ticket;
        self.scratch.queue.push((index as u32, self.ticket));
    }

    fn pop(&mut self) -> Option<usize> {
        while let Some(&(index, ticket)) = self.scratch.queue.get(self.head) {
            self.head += 1;
            if self.world.squares[index as usize].ticket == ticket {
                return Some(index as usize);
            }
        }
        self.scratch.queue.clear();
        self.head = 0;
        None
    }

    /// The neighbours of a tile that are in reach and further from the camera, with which side of
    /// the tile they are on.
    fn behind(&self, x: i32, z: i32) -> impl Iterator<Item = (i32, i32, u8)> + use<> {
        let list = [
            (x <= self.gx && x > self.x.0, (x - 1, z, side::WEST)),
            (x >= self.gx && x < self.x.1 - 1, (x + 1, z, side::EAST)),
            (z <= self.gz && z > self.z.0, (x, z - 1, side::SOUTH)),
            (z >= self.gz && z < self.z.1 - 1, (x, z + 1, side::NORTH)),
        ];
        list.into_iter().filter(|n| n.0).map(|n| n.1)
    }

    /// Queues the unfinished neighbours that are closer to the camera, on those `sides` of the tile.
    fn push_front(&mut self, level: usize, x: i32, z: i32, sides: u8) {
        for (on, x, z, side) in [
            (x < self.gx, x + 1, z, side::EAST),
            (z < self.gz, x, z + 1, side::NORTH),
            (x > self.gx, x - 1, z, side::WEST),
            (z > self.gz, x, z - 1, side::SOUTH),
        ] {
            if on
                && sides & side != 0
                && let Some(index) = self.world.index(level, x, z)
                && self.world.squares[index].to_finish
            {
                self.push(index);
            }
        }
    }

    /// Draws a square and all those that this makes ready.
    fn fill(&mut self, first: usize, mut careful: bool) {
        self.push(first);
        while let Some(index) = self.pop() {
            let square = &self.world.squares[index];
            if !square.to_finish {
                continue;
            }
            let (level, x, z) = (square.level as usize, square.x as i32, square.z as i32);
            if square.to_start {
                if careful && self.must_wait(index, level, x, z) {
                    continue;
                }
                careful = true;
                self.start(index, x, z);
                let sides = self.world.squares[index].all_sides;
                if sides != 0 {
                    self.push_front(level, x, z, sides);
                }
            }

            let square = &self.world.squares[index];
            if square.wall_sides != 0 {
                let (sides, before) = (square.wall_sides, square.wall_before);
                let blocks = |(s, on): (&u32, &u8)| self.world.sprites[*s as usize].drawn != self.world.frame && on & sides == before;
                if !square.sprites().iter().zip(&square.sides).any(blocks) {
                    self.wall(index, x, z, 0, u8::MAX);
                    self.world.squares[index].wall_sides = 0;
                }
            }
            if self.world.squares[index].has_sprites {
                let wait = self.sprites(index, level).unwrap_or(false);
                self.world.squares[index].has_sprites = wait;
                if wait {
                    continue;
                }
            }

            let square = &self.world.squares[index];
            let open = |(x, z, _)| self.world.index(level, x, z).is_some_and(|i| self.world.squares[i].to_finish);
            if !square.to_finish || square.wall_sides != 0 || self.behind(x, z).any(open) {
                continue;
            }
            self.finish(index, x, z);
            if level < 3
                && let Some(above) = self.world.index(level + 1, x, z)
                && self.world.squares[above].to_finish
            {
                self.push(above);
            }
            self.push_front(level, x, z, u8::MAX);
        }
    }

    /// Whether something further away has to be drawn before this square can be started.
    fn must_wait(&self, index: usize, level: usize, x: i32, z: i32) -> bool {
        let world = &*self.world;
        let square = |level: usize, x: i32, z: i32| world.index(level, x, z).map(|i| &world.squares[i]);
        if level > 0 && square(level - 1, x, z).is_some_and(|s| s.to_finish) {
            return true;
        }
        let sides = world.squares[index].all_sides;
        self.behind(x, z).any(|(x, z, side)| square(level, x, z).is_some_and(|s| s.to_finish && (s.to_start || sides & side == 0)))
    }

    /// Draws the ground if it can be seen. Returns whether it did.
    fn ground(&mut self, index: usize, home: usize, x: i32, z: i32) -> bool {
        let square = &self.world.squares[index];
        if square.quick.is_none() && square.ground.is_none() {
            return false;
        }
        if self.scratch.occlusion.ground_hidden(&self.world.relief.heights, home, x, z) {
            return false;
        }
        let pen = &mut self.painter.raster.pen;
        // Which tile was clicked shows only when it is drawn.
        if self.painter.click.is_none() && pen.reuse(index as u64, None) {
            return true;
        }
        pen.open(index as u64);
        let drawn = match (&square.quick, &square.ground) {
            (Some(quick), _) => self.painter.quick_ground(quick, self.world.relief.corners(home, x, z), (x, z)),
            (_, Some(ground)) => self.painter.ground(ground, (x, z)),
            _ => None,
        };
        self.painter.raster.pen.close(None, true, drawn.is_some());
        true
    }

    /// Draws one half of a wall if it is on one of the `edges` and not hidden.
    fn wall(&mut self, index: usize, x: i32, z: i32, half: usize, edges: u8) {
        let square = &mut self.world.squares[index];
        let Some(wall) = &mut square.wall else { return };
        if wall.types[half] & edges == 0
            || self.scratch.occlusion.wall_hidden(&self.world.relief.heights, self.painter.camera, square.home as usize, x, z, wall.types[half])
        {
            return;
        }
        if let Some(model) = &mut wall.models[half] {
            let at = self.painter.relative([x * 128 + 64, wall.y, z * 128 + 64]);
            self.painter.loc(model, 0, at, wall.typecode);
        }
    }

    fn decor(&mut self, index: usize, x: i32, z: i32, edges: u8, front: bool) {
        let square = &mut self.world.squares[index];
        let Some(decor) = &mut square.decor else { return };
        let above = decor.model.above();
        if !self.scratch.occlusion.tile_hidden(&self.world.relief.heights, square.home as usize, x, z, above) {
            self.painter.decor(decor, x, z, edges, front);
        }
    }

    fn sprite(&mut self, id: u32) {
        let sprite = &mut self.world.sprites[id as usize];
        let at = self.painter.relative([sprite.x, sprite.y, sprite.z]);
        match &mut sprite.model {
            SpriteModel::Loc(model) => self.painter.loc(model, sprite.yaw, at, sprite.typecode),
            SpriteModel::Mobile(i) => {
                if let Some(mobile) = self.mobiles.get_mut(*i) {
                    self.painter.mobile(mobile, at);
                }
            }
        }
    }

    /// Draws the ground and everything on the tile that is behind what may walk there.
    fn start(&mut self, index: usize, x: i32, z: i32) {
        self.world.squares[index].to_start = false;
        if let Some(below) = self.world.squares[index].below {
            let below = below as usize;
            self.ground(below, 0, x, z);
            if let Some(wall) = &mut self.world.squares[below].wall
                && let Some(model) = &mut wall.models[0]
            {
                let at = self.painter.relative([x * 128 + 64, wall.y, z * 128 + 64]);
                self.painter.loc(model, 0, at, wall.typecode);
            }
            for i in 0..self.world.squares[below].sprite_count as usize {
                self.sprite(self.world.squares[below].sprites[i]);
            }
        }

        let ground = self.ground(index, self.world.squares[index].home as usize, x, z);
        let square = &mut self.world.squares[index];
        if square.wall.is_some() || square.decor.is_some() {
            let step = |camera: i32, tile: i32| if camera == tile { 1 } else { 2 * (camera < tile) as usize };
            let way = step(self.gx, x) + 3 * step(z, self.gz);
            square.front = FRONT[way];
            if let Some(wall) = &square.wall {
                let kind = wall.types[0];
                if kind & ACROSS[way] == 0 {
                    square.wall_sides = 0;
                } else {
                    let (sides, before) = &DIAGONAL[match kind {
                        16 => 0,
                        32 => 1,
                        64 => 2,
                        _ => 3,
                    }];
                    (square.wall_sides, square.wall_before) = (*sides, before[way]);
                    square.wall_after = sides - before[way];
                }
                self.wall(index, x, z, 0, BACK[way]);
                self.wall(index, x, z, 1, BACK[way]);
            }
            self.decor(index, x, z, BACK[way], false);
        }
        if ground {
            let square = &mut self.world.squares[index];
            if let Some(decor) = &mut square.floor_decor {
                let at = self.painter.relative([x * 128 + 64, decor.y, z * 128 + 64]);
                self.painter.loc(&mut decor.model, 0, at, decor.typecode);
            }
            if let Some(objs) = square.objs.as_mut().filter(|o| o.raise == 0) {
                self.painter.objs(objs, x, z);
            }
        }
    }

    /// Draws what stands on the tile and is ready for it, furthest first. Returns whether something
    /// still has to wait, or `None` if a tile is missing, where the original gives up on the rest.
    fn sprites(&mut self, index: usize, level: usize) -> Option<bool> {
        let world = &mut *self.world;
        let square = &world.squares[index];
        let after = square.wall_after;
        let mut wait = false;
        self.scratch.crowd.clear();
        'sprites: for &id in square.sprites() {
            let sprite = &world.sprites[id as usize];
            if sprite.drawn == world.frame {
                continue;
            }
            let ((x0, z0), (x1, z1)) = (sprite.min, sprite.max);
            for x in x0..=x1 {
                for z in z0..=z1 {
                    let other = &world.squares[world.index(level, x as i32, z as i32)?];
                    let mut sides = 0;
                    for (on, side) in [(x > x0, side::WEST), (x < x1, side::EAST), (z > z0, side::SOUTH), (z < z1, side::NORTH)] {
                        sides |= if on { side } else { 0 };
                    }
                    if other.to_start || other.wall_sides != 0 && sides & other.wall_sides == after {
                        wait = true;
                        continue 'sprites;
                    }
                }
            }
            let distance = |camera: i32, min: u8, max: u8| (camera - min as i32).max(max as i32 - camera);
            world.sprites[id as usize].distance = distance(self.gx, x0, x1) + distance(self.gz, z0, z1);
            self.scratch.crowd.push(id);
        }

        loop {
            let mut furthest: Option<(u32, i32)> = None;
            for &id in &self.scratch.crowd {
                let sprite = &self.world.sprites[id as usize];
                if sprite.drawn == self.world.frame {
                    continue;
                }
                let camera = self.painter.camera;
                let square = |s: u32| {
                    let s = &self.world.sprites[s as usize];
                    (s.x - camera[0]).pow(2) + (s.z - camera[2]).pow(2)
                };
                let further = |(best, distance): (u32, i32)| sprite.distance > distance || sprite.distance == distance && square(id) > square(best);
                if furthest.map_or(sprite.distance > -50, further) {
                    furthest = Some((id, sprite.distance));
                }
            }
            let Some((id, _)) = furthest else { return Some(wait) };
            let sprite = &mut self.world.sprites[id as usize];
            sprite.drawn = self.world.frame;
            let (min, max) = (sprite.min, sprite.max);
            let above = match &sprite.model {
                SpriteModel::Loc(model) => model.above(),
                SpriteModel::Mobile(i) => self.mobiles.get(*i).map_or(0, |m| m.extent),
            };
            let home = self.world.squares[index].home as usize;
            if !self.scratch.occlusion.sprite_hidden(&self.world.relief.heights, home, min, max, above) {
                self.sprite(id);
            }
            for sx in min.0 as i32..=max.0 as i32 {
                for sz in min.1 as i32..=max.1 as i32 {
                    let other = self.world.index(level, sx, sz)?;
                    let square = &self.world.squares[other];
                    if square.wall_sides != 0 || other != index && square.to_finish {
                        self.push(other);
                    }
                }
            }
        }
    }

    /// Draws what is in front of everything that stands on the tile.
    fn finish(&mut self, index: usize, x: i32, z: i32) {
        let square = &mut self.world.squares[index];
        square.to_finish = false;
        self.left -= 1;
        if let Some(objs) = square.objs.as_mut().filter(|o| o.raise != 0) {
            self.painter.objs(objs, x, z);
        }
        let front = square.front;
        if front != 0 {
            self.decor(index, x, z, front, true);
            self.wall(index, x, z, 1, front);
            self.wall(index, x, z, 0, front);
        }
    }

    /// The square of the camera, and how far tiles are drawn from there.
    pub fn reach(camera: i32) -> (i32, (i32, i32)) {
        let tile = camera / 128;
        (tile, ((tile - REACH).max(0), (tile + REACH).min(END)))
    }
}
