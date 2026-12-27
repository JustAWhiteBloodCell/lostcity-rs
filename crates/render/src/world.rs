//! The scene graph: what stands on each tile. Built in `build`, drawn in `walk`.

use crate::assets::RenderAssets;
use crate::ground::{Ground, QuickGround};
use crate::map::Floor;
use crate::mobile::{Look, Mobile, MobileKind};
use crate::model::Model;
use crate::occlude::Occluder;
use crate::terrain::{LEVELS, Relief, is_tile};
use lc_cache::config::{Configs, SeqType};
use lc_cache::{Layer, SIZE};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub(crate) const NONE: u16 = u16::MAX;
/// How many things of any size may overlap on one tile.
pub(crate) const CROWD: usize = 5;

/// Which tiles around something large it also covers, as seen from one of its tiles.
pub(crate) mod side {
    pub const WEST: u8 = 1;
    pub const NORTH: u8 = 2;
    pub const EAST: u8 = 4;
    pub const SOUTH: u8 = 8;
}

/// What building and changing a scene draws on.
pub struct Build<'a> {
    pub assets: &'a RenderAssets,
    pub config: &'a Configs,
    /// The client clock, in 50ths of a second.
    pub cycle: i32,
    /// A number from 0 up to 1. Animated locs start at a random point.
    pub random: &'a mut dyn FnMut() -> f64,
}

/// A loc that may look different from one frame to the next.
pub(crate) struct LocAnim {
    id: u16,
    shape: u8,
    angle: u8,
    corners: [i32; 4],
    /// -1 once the animation is over.
    seq: i32,
    frame: i32,
    since: i32,
    /// Height when last drawn.
    pub extent: i32,
    /// The latest model with the loc and frame it is of.
    model: Option<(u16, i32, Arc<Model>)>,
}

pub(crate) enum LocModel {
    Still(Arc<Model>),
    Anim(Box<LocAnim>),
    /// Waits for its neighbours to share light with; only while building.
    Unlit(usize),
}

fn delay(assets: &RenderAssets, seq: &SeqType, index: i32) -> i32 {
    let Some(frame) = usize::try_from(index).ok().and_then(|i| seq.frames.get(i)) else { return 1 };
    let stored = || assets.frame(frame.frame as i16 as i32).map_or(0, |f| f.delay as i32);
    match if frame.delay != 0 { frame.delay } else { stored() } {
        0 => 1,
        delay => delay,
    }
}

impl LocAnim {
    pub fn new(build: &mut Build, id: u16, shape: u8, angle: u8, corners: [i32; 4], seq: i32) -> Self {
        let mut anim = Self::from_start(id, shape, angle, corners, seq, build.cycle);
        if let Some(kind) = build.config.seqs.get(seq as usize)
            && kind.loops != -1
        {
            anim.frame = ((build.random)() * kind.frames.len() as f64) as i32;
            anim.since -= ((build.random)() * delay(build.assets, kind, anim.frame) as f64) as i32;
        }
        anim
    }

    fn from_start(id: u16, shape: u8, angle: u8, corners: [i32; 4], seq: i32, since: i32) -> Self {
        LocAnim { id, shape, angle, corners, seq, frame: 0, since, extent: 1000, model: None }
    }

    /// Moves on to the current time and returns what to draw, if anything, and the frame that is.
    pub fn model(&mut self, assets: &RenderAssets, config: &Configs, cycle: i32, varps: &[i32]) -> Option<(&Arc<Model>, i32)> {
        let mut frame = -1;
        if let Some(seq) = config.seqs.get(self.seq as usize) {
            let mut elapsed = cycle - self.since;
            if elapsed > 100 && seq.loops > 0 {
                elapsed = 100;
            }
            let count = seq.frames.len() as i32;
            loop {
                let delay = delay(assets, seq, self.frame);
                if elapsed <= delay {
                    break;
                }
                elapsed -= delay;
                self.frame += 1;
                if self.frame >= count {
                    self.frame -= seq.loops;
                    if !(0..count).contains(&self.frame) {
                        self.seq = -1;
                        break;
                    }
                }
            }
            self.since = cycle - elapsed;
            if self.seq != -1 {
                frame = seq.frames.get(self.frame as usize).map_or(-1, |f| f.frame as i16 as i32);
            }
        }

        // Some locs look like another one, depending on a variable.
        let mut id = self.id;
        let kind = config.locs.get(id as usize)?;
        if !kind.multiloc.is_empty() {
            let bits = config.varbits.get(kind.multivarbit as usize)?;
            let value = bits.extract(varps.get(bits.basevar as usize).copied().unwrap_or(0));
            id = u16::try_from(*kind.multiloc.get(value as usize)?).ok()?;
        }
        if self.model.as_ref().is_none_or(|m| (m.0, m.1) != (id, frame)) {
            self.model = settled(assets, config, id, self.shape, self.angle, self.corners, frame).map(|m| (id, frame, m));
        }
        let model = self.model.as_ref().map(|m| &m.2)?;
        self.extent = model.bounds.above;
        // The loc may have changed as well, so it goes in too.
        Some((model, frame << 16 | id as i32))
    }
}

impl LocModel {
    /// Height of what it looked like last.
    pub fn above(&self) -> i32 {
        match self {
            LocModel::Still(model) => model.bounds.above,
            LocModel::Anim(anim) => anim.extent,
            LocModel::Unlit(_) => 0,
        }
    }
}

/// A loc shaped to the ground, if it is one that does that.
fn settled(assets: &RenderAssets, config: &Configs, id: u16, shape: u8, angle: u8, corners: [i32; 4], frame: i32) -> Option<Arc<Model>> {
    let model = assets.loc(config, id, shape, angle, frame)?;
    if !config.locs[id as usize].hillskew {
        return Some(model);
    }
    let mut model = Model::clone(&model);
    assets.settle(config, id, &mut model, corners);
    Some(Arc::new(model))
}

pub(crate) struct Wall {
    /// The second is the other half of an L.
    pub models: [Option<LocModel>; 2],
    /// Which edge or corner of the tile each half is at.
    pub types: [u8; 2],
    pub y: i32,
    pub typecode: i32,
    pub shape: u8,
    pub angle: u8,
}

pub(crate) struct Decor {
    pub model: LocModel,
    /// Relative to the middle of the tile.
    pub offset: (i32, i32),
    pub y: i32,
    /// The edge it hangs on, or for diagonal walls 256 or 512 or both by which side it is on.
    pub kind: u16,
    pub yaw: i32,
    pub typecode: i32,
}

pub(crate) struct FloorDecor {
    pub model: LocModel,
    pub y: i32,
    pub typecode: i32,
}

pub(crate) struct Obj {
    pub id: u16,
    pub count: i32,
    pub model: Option<Arc<Model>>,
}

/// Up to three objects lying on a tile, bottom first.
pub(crate) struct ObjPile {
    pub objs: [Option<Obj>; 3],
    pub y: i32,
    /// Height of the loc they lie on.
    pub raise: i32,
    pub typecode: i32,
}

pub(crate) enum SpriteModel {
    Loc(LocModel),
    /// Index into the mobiles of the frame.
    Mobile(usize),
}

/// Something that may cover several tiles.
pub(crate) struct Sprite {
    pub model: SpriteModel,
    pub level: u8,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub yaw: i32,
    /// Tiles covered, inclusive.
    pub min: (u8, u8),
    pub max: (u8, u8),
    pub typecode: i32,
    /// Of a loc.
    pub shape: u8,
    pub angle: u8,
    /// Last frame in which it was drawn or found hidden.
    pub drawn: u32,
    pub distance: i32,
}

/// A tile on one level, with the state of drawing it.
#[derive(Default)]
pub(crate) struct Square {
    /// The level it is drawn on, and the one whose heights it has. Under bridges they differ.
    pub level: u8,
    pub home: u8,
    pub x: u8,
    pub z: u8,
    /// Hidden while the view ends below this level.
    pub drawn_from: u8,
    pub quick: Option<QuickGround>,
    pub ground: Option<Box<Ground>>,
    pub floor: Floor,
    pub wall: Option<Box<Wall>>,
    pub decor: Option<Box<Decor>>,
    pub floor_decor: Option<Box<FloorDecor>>,
    pub objs: Option<Box<ObjPile>>,
    pub sprites: [u32; CROWD],
    pub sides: [u8; CROWD],
    pub sprite_count: u8,
    pub all_sides: u8,
    /// What is under a bridge here.
    pub below: Option<u16>,

    /// Yet to be drawn at all, and yet to be finished.
    pub to_start: bool,
    pub to_finish: bool,
    pub has_sprites: bool,
    /// For a wall that sprites pass behind on some sides and in front of on others: those sides,
    /// the ones to draw before it, and the ones to draw after.
    pub wall_sides: u8,
    pub wall_before: u8,
    pub wall_after: u8,
    /// Walls and decor that are drawn last.
    pub front: u8,
    /// Its latest place in the queue.
    pub ticket: u32,
}

impl Square {
    pub fn sprites(&self) -> &[u32] {
        &self.sprites[..self.sprite_count as usize]
    }
}

/// A scene that can be drawn: 104 by 104 tiles on four levels, with everything that stands there.
/// Keep one for each view; the models and textures it shows are shared.
pub struct World {
    pub relief: Relief,
    /// Indices into `squares`.
    pub(crate) grid: Vec<u16>,
    pub(crate) squares: Vec<Square>,
    pub(crate) sprites: Vec<Sprite>,
    free: Vec<u32>,
    /// By the highest level that is drawn.
    pub(crate) occluders: [Vec<Occluder>; LEVELS],
    /// Set in low detail, where only one level exists.
    pub(crate) only: Option<u8>,
    pub(crate) frame: u32,
    /// Different for every world, and after every change to one.
    pub(crate) version: u64,
}

/// A number that no other call returns.
fn new_version() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[inline(always)]
pub(crate) fn slot(level: usize, x: i32, z: i32) -> usize {
    (level * SIZE + x as usize) * SIZE + z as usize
}

/// Bits 29 and 30 of a typecode tell what it is of.
pub(crate) fn is_loc(typecode: i32) -> bool {
    typecode >> 29 & 3 == 2
}

pub(crate) fn loc_id(typecode: i32) -> usize {
    (typecode >> 14 & 0x7fff) as usize
}

const DECOR_SIDE: [(i32, i32); 4] = [(1, 0), (0, -1), (-1, 0), (0, 1)];

/// A loc to place, on a level of the scene graph.
#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub level: usize,
    pub x: i32,
    pub z: i32,
    pub id: u16,
    pub shape: u8,
    pub angle: u8,
    /// Ground heights around it.
    pub corners: [i32; 4],
}

impl World {
    pub(crate) fn empty(relief: Relief, only: Option<u8>) -> Self {
        let mut world = World {
            relief,
            grid: vec![NONE; LEVELS * SIZE * SIZE],
            squares: Vec::new(),
            sprites: Vec::new(),
            free: Vec::new(),
            occluders: Default::default(),
            only,
            frame: 0,
            version: new_version(),
        };
        let base = only.unwrap_or(0) as usize;
        for x in 0..SIZE as i32 {
            for z in 0..SIZE as i32 {
                world.add_square(base, x, z);
            }
        }
        world
    }

    pub(crate) fn index(&self, level: usize, x: i32, z: i32) -> Option<usize> {
        let at = *self.grid.get(slot(level, x, z)).filter(|_| is_tile(x, z))?;
        (at != NONE).then_some(at as usize)
    }

    pub(crate) fn square(&mut self, level: usize, x: i32, z: i32) -> Option<&mut Square> {
        self.index(level, x, z).map(|i| &mut self.squares[i])
    }

    /// The free-standing loc whose south-west corner is on a square.
    pub(crate) fn scenery(&self, index: usize) -> Option<u32> {
        let square = &self.squares[index];
        square.sprites().iter().copied().find(|&s| {
            let sprite = &self.sprites[s as usize];
            is_loc(sprite.typecode) && sprite.min == (square.x, square.z)
        })
    }

    /// Returns the square, creating it if needed.
    pub(crate) fn add_square(&mut self, level: usize, x: i32, z: i32) -> &mut Square {
        let slot = &mut self.grid[slot(level, x, z)];
        if *slot == NONE {
            // At most four levels and what is under bridges, so this fits.
            *slot = self.squares.len() as u16;
            self.squares.push(Square { level: level as u8, home: level as u8, x: x as u8, z: z as u8, ..Default::default() });
        }
        let index = *slot as usize;
        &mut self.squares[index]
    }

    /// Like [`Self::add_square`], along with all squares below.
    pub(crate) fn add_column(&mut self, level: usize, x: i32, z: i32) -> &mut Square {
        for below in 0..level {
            self.add_square(below, x, z);
        }
        self.add_square(level, x, z)
    }

    /// Lowers a column of tiles by one, because its ground level is a bridge.
    pub(crate) fn lower(&mut self, x: i32, z: i32) {
        let below = self.index(0, x, z);
        for level in 0..LEVELS - 1 {
            let above = self.grid[slot(level + 1, x, z)];
            self.grid[slot(level, x, z)] = above;
            let Some(square) = self.squares.get_mut(above as usize) else { continue };
            square.level -= 1;
            for &s in &square.sprites[..square.sprite_count as usize] {
                let sprite = &mut self.sprites[s as usize];
                if is_loc(sprite.typecode) && sprite.min == (x as u8, z as u8) {
                    sprite.level -= 1;
                }
            }
        }
        self.add_square(0, x, z).below = below.map(|i| i as u16);
        self.grid[slot(LEVELS - 1, x, z)] = NONE;
    }

    /// Places something on all tiles it covers. Fails if it leaves the scene or a tile is crowded.
    pub(crate) fn add_sprite(&mut self, sprite: Sprite, (x0, z0): (i32, i32), (x1, z1): (i32, i32)) -> Option<u32> {
        let level = sprite.level as usize;
        for x in x0..=x1 {
            for z in z0..=z1 {
                if !is_tile(x, z) || self.square(level, x, z).is_some_and(|s| s.sprite_count as usize >= CROWD) {
                    return None;
                }
            }
        }
        let sprite = Sprite { min: (x0 as u8, z0 as u8), max: (x1 as u8, z1 as u8), ..sprite };
        let id = match self.free.pop() {
            Some(id) => {
                self.sprites[id as usize] = sprite;
                id
            }
            None => {
                self.sprites.push(sprite);
                self.sprites.len() as u32 - 1
            }
        };
        for x in x0..=x1 {
            for z in z0..=z1 {
                let mut sides = 0;
                for (on, side) in [(x > x0, side::WEST), (x < x1, side::EAST), (z > z0, side::SOUTH), (z < z1, side::NORTH)] {
                    sides |= if on { side } else { 0 };
                }
                let square = self.add_column(level, x, z);
                square.sprites[square.sprite_count as usize] = id;
                square.sides[square.sprite_count as usize] = sides;
                square.sprite_count += 1;
                square.all_sides |= sides;
            }
        }
        Some(id)
    }

    pub(crate) fn remove_sprite(&mut self, id: u32) {
        let Sprite { level, min, max, .. } = self.sprites[id as usize];
        for x in min.0..=max.0 {
            for z in min.1..=max.1 {
                let Some(square) = self.square(level as usize, x as i32, z as i32) else { continue };
                let count = square.sprite_count as usize;
                if let Some(i) = square.sprites().iter().position(|&s| s == id) {
                    square.sprites.copy_within(i + 1..count, i);
                    square.sides.copy_within(i + 1..count, i);
                    square.sprite_count -= 1;
                }
                square.all_sides = square.sides[..square.sprite_count as usize].iter().fold(0, |all, s| all | s);
            }
        }
        self.free.push(id);
    }

    /// Adds what a loc looks like. `width` and `length` are for free-standing ones. Returns whether
    /// one of those found a place.
    pub(crate) fn place(&mut self, build: &mut Build, at: Placement, unlit: &mut Option<&mut Vec<Model>>) -> bool {
        let Placement { level, x, z, id, shape, angle, mut corners } = at;
        let Some(kind) = build.config.locs.get(id as usize) else { return false };
        let y = corners.iter().sum::<i32>() >> 2;
        let typecode = x + (z << 7) + ((id as i32) << 14) + 0x4000_0000;
        let typecode = if kind.active { typecode } else { typecode.wrapping_add(i32::MIN) };
        if (4..9).contains(&shape) && kind.hillskew {
            // The model is not turned until it is drawn, so turn the ground the other way.
            corners.rotate_right(angle as usize);
        }

        let mut model = |shape: u8, angle: u8| {
            if kind.anim != -1 || !kind.multiloc.is_empty() {
                return Some(LocModel::Anim(Box::new(LocAnim::new(build, id, shape, angle, corners, kind.anim))));
            }
            let model = settled(build.assets, build.config, id, shape, angle, corners, -1)?;
            match unlit {
                Some(list) if kind.sharelight => {
                    list.push(Model::clone(&model));
                    Some(LocModel::Unlit(list.len() - 1))
                }
                _ => Some(LocModel::Still(model)),
            }
        };
        let wall = |world: &mut World, models: [Option<LocModel>; 2], types: [u8; 2]| {
            if models.iter().any(Option::is_some) {
                world.add_column(level, x, z).wall = Some(Box::new(Wall { models, types, y, typecode, shape, angle }));
            }
        };
        let edge = |angle: u8| 1u8 << angle;
        match shape {
            0 => wall(self, [model(0, angle), None], [edge(angle), 0]),
            1 | 3 => wall(self, [model(shape, angle), None], [16 << angle, 0]),
            2 => {
                let other = (angle + 1) & 3;
                wall(self, [model(2, angle + 4), model(2, other)], [edge(angle), edge(other)]);
            }
            4..=8 => {
                let Some(model) = model(4, 0) else { return false };
                let mut offset = (0, 0);
                if shape == 5 {
                    let wall = self.square(level, x, z).and_then(|s| s.wall.as_ref()).map_or(0, |w| w.typecode);
                    let width = build.config.locs.get(loc_id(wall)).filter(|_| wall > 0).map_or(16, |l| l.wallwidth);
                    let (dx, dz) = DECOR_SIDE[angle as usize & 3];
                    offset = (dx * width, dz * width);
                }
                let (yaw, kind) = match shape {
                    4 | 5 => (angle as i32 * 512, edge(angle) as u16),
                    _ => (angle as i32, 256 * (shape as u16 - 5)),
                };
                self.add_column(level, x, z).decor = Some(Box::new(Decor { model, offset, y, kind, yaw, typecode }));
            }
            22 => {
                if let Some(model) = model(22, angle) {
                    self.add_square(level, x, z).floor_decor = Some(Box::new(FloorDecor { model, y, typecode }));
                }
            }
            _ => {
                let centrepiece = matches!(shape, 10 | 11);
                let Some(model) = model(if centrepiece { 10 } else { shape }, angle) else { return false };
                let (width, length) = match angle {
                    _ if !centrepiece => (1, 1),
                    1 | 3 => (kind.length as i32, kind.width as i32),
                    _ => (kind.width as i32, kind.length as i32),
                };
                let sprite = Sprite {
                    model: SpriteModel::Loc(model),
                    level: level as u8,
                    x: x * 128 + width * 64,
                    y,
                    z: z * 128 + length * 64,
                    yaw: if shape == 11 { 256 } else { 0 },
                    min: (0, 0),
                    max: (0, 0),
                    typecode,
                    shape,
                    angle,
                    drawn: 0,
                    distance: 0,
                };
                return self.add_sprite(sprite, (x, z), (x + width - 1, z + length - 1)).is_some();
            }
        }
        false
    }

    /// Replaces the loc of one layer of a tile, or takes it away. `level` is the one people walk on.
    /// Does nothing on the outermost tiles, which never have locs, and for levels that a low-detail
    /// scene leaves out.
    pub fn change_loc(&mut self, build: &mut Build, (level, x, z): (u8, u8, u8), layer: Layer, new: Option<(u16, u8, u8)>) {
        self.version = new_version();
        let last = SIZE as u8 - 2;
        if !(1..=last).contains(&x) || !(1..=last).contains(&z) || level as usize >= LEVELS || self.only.is_some_and(|only| only != level) {
            return;
        }
        let (x, z, level) = (x as i32, z as i32, level as usize);
        if let Some(index) = self.index(level, x, z) {
            match layer {
                Layer::Wall => self.squares[index].wall = None,
                Layer::WallDecor => self.squares[index].decor = None,
                Layer::GroundDecor => self.squares[index].floor_decor = None,
                Layer::Ground => {
                    if let Some(id) = self.scenery(index) {
                        let old = build.config.locs.get(loc_id(self.sprites[id as usize].typecode));
                        self.remove_sprite(id);
                        // The original gives up here for one that might reach over the edge.
                        if old.is_some_and(|l| x.max(z) + l.width.max(l.length) as i32 > SIZE as i32 - 1) {
                            return;
                        }
                    }
                }
            }
        }
        if let Some((id, shape, angle)) = new {
            let corners = self.relief.corners(self.relief.stored_level(level as u8, x, z), x, z);
            self.place(build, Placement { level, x, z, id, shape, angle: angle & 3, corners }, &mut None);
        }
    }

    /// Plays an animation once on the loc of one layer of a tile, if there is one. `shape` and `angle`
    /// are what it looks like meanwhile and afterwards. `level` is the one people walk on.
    pub fn animate_loc(&mut self, build: &mut Build, (level, x, z): (u8, u8, u8), layer: Layer, shape: u8, angle: u8, seq: u16) {
        self.version = new_version();
        // The original leaves out the last row and column, which have no far corners.
        if x.max(z) as usize >= SIZE - 1 || level as usize >= LEVELS {
            return;
        }
        let (x, z, level, angle) = (x as i32, z as i32, level as usize, angle & 3);
        let Some(index) = self.index(level, x, z) else { return };
        // Unlike a new loc, it follows the ground of its own level, even on a bridge.
        let corners = self.relief.corners(level, x, z);
        let anim = |typecode: i32, shape: u8, angle: u8| {
            LocModel::Anim(Box::new(LocAnim::from_start(loc_id(typecode) as u16, shape, angle, corners, seq as i32, build.cycle)))
        };
        let scenery = self.scenery(index);
        let square = &mut self.squares[index];
        match layer {
            Layer::Wall => {
                if let Some(wall) = &mut square.wall {
                    if shape == 2 {
                        wall.models = [angle + 4, (angle + 1) & 3].map(|angle| Some(anim(wall.typecode, 2, angle)));
                    } else {
                        wall.models[0] = Some(anim(wall.typecode, shape, angle));
                    }
                }
            }
            Layer::WallDecor => {
                if let Some(decor) = &mut square.decor {
                    decor.model = anim(decor.typecode, 4, 0);
                }
            }
            Layer::Ground => {
                if let Some(sprite) = scenery.map(|id| &mut self.sprites[id as usize]) {
                    sprite.model = SpriteModel::Loc(anim(sprite.typecode, if shape == 11 { 10 } else { shape }, angle));
                }
            }
            Layer::GroundDecor => {
                if let Some(decor) = &mut square.floor_decor {
                    decor.model = anim(decor.typecode, 22, angle);
                }
            }
        }
    }

    /// Shows the most valuable of the objects on a tile, given as id and count, on top of up to two
    /// others. Moves that one to the front, as the original does to its list; call this again with
    /// the same list whenever it changes or the locs under it do.
    pub fn set_objs(&mut self, config: &Configs, (level, x, z): (u8, u8, u8), pile: &mut [(u16, i32)]) {
        self.version = new_version();
        let (x, z, level) = (x as i32, z as i32, level as usize);
        if !is_tile(x, z) || level >= LEVELS {
            return;
        }
        let mut top = None;
        for (i, &(id, count)) in pile.iter().enumerate() {
            let Some(kind) = config.objs.get(id as usize) else { continue };
            let cost = if kind.stackable { kind.cost.wrapping_mul(count.wrapping_add(1)) } else { kind.cost };
            if cost > top.map_or(-99_999_999, |(_, best)| best) {
                top = Some((i, cost));
            }
        }
        let Some((top, _)) = top else {
            if let Some(square) = self.square(level, x, z) {
                square.objs = None;
            }
            return;
        };
        pile[..=top].rotate_right(1);
        let first = pile[0];
        let second = pile.iter().find(|o| o.0 != first.0);
        let third = second.and_then(|s| pile.iter().find(|o| o.0 != first.0 && o.0 != s.0));
        let objs = [second, third, Some(&first)].map(|o| o.map(|&(id, count)| Obj { id, count, model: None }));

        let raise = self.index(level, x, z).map_or(0, |i| {
            let models = self.squares[i].sprites().iter().map(|&s| &self.sprites[s as usize].model);
            models.fold(0, |most, model| if let SpriteModel::Loc(LocModel::Still(m)) = model { most.max(m.raise) } else { most })
        });
        let y = self.relief.height_at(x * 128 + 64, z * 128 + 64, level as u8);
        let typecode = x + (z << 7) + 0x6000_0000;
        self.add_square(level, x, z).objs = Some(Box::new(ObjPile { objs, y, raise, typecode }));
    }
}

impl World {
    /// Puts the mobiles of a frame in their places, in the order given: of several that stand still
    /// in the middle of one tile, only the first shows. Returns what to take out again.
    pub(crate) fn add_mobiles(&mut self, config: &Configs, level: u8, mobiles: &[Mobile], placed: &mut Vec<u32>) {
        placed.clear();
        let mut occupied = [0u128; SIZE];
        for (i, mobile) in mobiles.iter().enumerate() {
            let (x, z) = (mobile.x, mobile.z);
            let (mut padding, mut reaches, mut tiles) = (60, false, None);
            if let MobileKind::Body(body) = &mobile.kind {
                if !is_tile(x >> 7, z >> 7) {
                    continue;
                }
                let size = match body.look {
                    Look::Npc(id) => config.npcs.get(id as usize).map_or(1, |k| k.size),
                    _ => 1,
                };
                padding = (size - 1) * 64 + 60;
                reaches = body.reaches;
                tiles = body.carried.map(|c| (c.min_tile, c.max_tile));
                if size == 1 && tiles.is_none() && x & 0x7f == 64 && z & 0x7f == 64 {
                    let (row, bit) = (&mut occupied[x as usize >> 7], 1 << (z >> 7));
                    if *row & bit != 0 {
                        continue;
                    }
                    *row |= bit;
                }
            }
            let (min, max) = tiles.unwrap_or_else(|| {
                let (mut x0, mut z0, mut x1, mut z1) = (x - padding, z - padding, x + padding, z + padding);
                if reaches {
                    let yaw = mobile.yaw;
                    z1 += if yaw > 640 && yaw < 1408 { 128 } else { 0 };
                    x1 += if yaw > 1152 && yaw < 1920 { 128 } else { 0 };
                    z0 -= if !(384..=1664).contains(&yaw) { 128 } else { 0 };
                    x0 -= if yaw > 128 && yaw < 896 { 128 } else { 0 };
                }
                ((x0 / 128, z0 / 128), (x1 / 128, z1 / 128))
            });
            let sprite = Sprite {
                model: SpriteModel::Mobile(i),
                level,
                x,
                y: mobile.y,
                z,
                yaw: mobile.yaw,
                min: (0, 0),
                max: (0, 0),
                typecode: mobile.typecode,
                shape: 0,
                angle: 0,
                drawn: 0,
                distance: 0,
            };
            placed.extend(self.add_sprite(sprite, min, max));
        }
    }
}
