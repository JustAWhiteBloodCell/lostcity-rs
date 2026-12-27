//! Decoded models and animations, and the lit models built from them. Shared by every session.

use crate::anim::AnimFrame;
use crate::model::{Light, Model};
use lc_cache::config::Configs;
use std::{
    collections::{BTreeSet, HashMap},
    hash::Hash,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
};

/// How many built models to keep.
const BUILT: usize = 1024;

/// What a player looks like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Outfit {
    pub gender: u8,
    /// Per body slot: 0 for nothing, 256 + body part, or 512 + object.
    pub worn: [u16; 12],
    /// Choices of hair, torso, legs, feet and skin colour.
    pub colours: [u8; 5],
}

/// A model shown in an interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Figure {
    /// A model file.
    Model(u16),
    /// The head of an NPC, for dialogue. Also stands for a player disguised as one.
    NpcHead(u16),
    /// The head of a player.
    Head(Outfit),
    /// An object, as the pile that 50 of it make.
    Object(u16),
    /// The player on the character design screen: body parts (`idk` ids), colour choices, and the
    /// sequence of standing still, whose first frame it is posed in.
    Design { parts: [Option<u16>; 7], colours: [u8; 5], ready_anim: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Loc { id: u16, shape: u8, angle: u8, frame: i32 },
    Npc(u16),
    Player(Outfit),
    Obj(u16),
    /// Projectiles turn it before it is lit.
    Spot { id: u16, frame: i32, lift: i32, lit: bool },
    Figure { figure: Figure, primary: i32, secondary: i32 },
}

impl Key {
    /// The animation frames it is posed in.
    fn frames(&self) -> [i32; 2] {
        match *self {
            Key::Loc { frame, .. } | Key::Spot { frame, .. } => [frame, -1],
            Key::Figure { primary, secondary, .. } => [primary, secondary],
            Key::Npc(_) | Key::Player(_) | Key::Obj(_) => [-1; 2],
        }
    }
}

/// Recently used models. When full, the older half goes.
#[derive(Default)]
struct Built {
    models: HashMap<Key, (Arc<Model>, u64)>,
    clock: u64,
}

/// Everything models are made of. Share it with `Arc`; files may be added while others draw.
#[derive(Default)]
pub struct RenderAssets {
    models: Vec<OnceLock<Option<Model>>>,
    frames: Vec<OnceLock<AnimFrame>>,
    built: Mutex<Built>,
    added: AtomicU32,
    wanted: Mutex<BTreeSet<u16>>,
}

/// Neither guarded value is ever left half changed.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) const LOC_LIGHT: Light = Light { ambient: 64, contrast: 768, from: [-50, -10, -50] };
const BODY_LIGHT: Light = Light { ambient: 64, contrast: 850, from: [-30, -50, -30] };

impl Light {
    fn plus(self, ambient: i32, contrast: i32) -> Light {
        Light { ambient: self.ambient + ambient, contrast: self.contrast + contrast, ..self }
    }
}

impl RenderAssets {
    /// `models` is how many model files the server has.
    pub fn new(models: usize) -> Self {
        let slots = |n: usize| std::iter::repeat_with(OnceLock::new).take(n).collect();
        RenderAssets { models: slots(models), frames: std::iter::repeat_with(OnceLock::new).take(1 << 15).collect(), ..Default::default() }
    }

    /// Adds an inflated model file. `None`, or a damaged file, stands for a model without faces.
    pub fn add_model(&self, id: u16, data: Option<&[u8]>) {
        if let Some(slot) = self.models.get(id as usize) {
            slot.get_or_init(|| data.and_then(Model::decode));
            self.added.fetch_add(1, Ordering::Release);
        }
    }

    /// Goes up when models are added, which may complete what was left out before.
    pub fn added(&self) -> u32 {
        self.added.load(Ordering::Acquire)
    }

    /// Adds an inflated animation file.
    pub fn add_anims(&self, data: &[u8]) {
        for (id, frame) in AnimFrame::decode(data) {
            if let Some(slot) = self.frames.get(id as usize) {
                // The first copy of a frame wins; there are no others with different contents.
                let _ = slot.set(frame);
            }
        }
    }

    /// How long each frame of the animations added so far shows by default, by id.
    pub fn frame_delays(&self) -> Box<[u16]> {
        self.frames.iter().map(|f| f.get().map_or(0, |f| f.delay as u16)).collect()
    }

    pub fn has_model(&self, id: u16) -> bool {
        self.models.get(id as usize).is_none_or(|m| m.get().is_some())
    }

    /// Takes the ids of models that drawing asked for and that are yet to be added. What needs them
    /// is left out until then.
    pub fn take_wanted(&self) -> Vec<u16> {
        std::mem::take(&mut *lock(&self.wanted)).into_iter().collect()
    }

    /// The model as stored.
    pub fn model(&self, id: u16) -> Option<Model> {
        match self.models.get(id as usize).map(OnceLock::get) {
            Some(Some(model)) => Some(model.clone().unwrap_or_default()),
            Some(None) => {
                lock(&self.wanted).insert(id);
                None
            }
            None => Some(Model::default()),
        }
    }

    /// Every listed model, or `None` if some are missing. Asks for all of them in one go.
    fn models(&self, ids: impl IntoIterator<Item = u16>) -> Option<Vec<Model>> {
        let models: Vec<_> = ids.into_iter().map(|id| self.model(id)).collect();
        models.into_iter().collect()
    }

    /// Frame ids are signed in the original, which loses the upper half of them.
    pub(crate) fn frame(&self, id: i32) -> Option<&AnimFrame> {
        self.frames.get(usize::try_from(id).ok()?)?.get()
    }

    fn built(&self, key: Key, build: impl FnOnce() -> Option<Model>) -> Option<Arc<Model>> {
        let touch = |built: &mut Built| {
            built.clock += 1;
            let clock = built.clock;
            built.models.get_mut(&key).map(|(model, used)| {
                *used = clock;
                model.clone()
            })
        };
        if let Some(model) = touch(&mut lock(&self.built)) {
            return Some(model);
        }
        // Built without holding the lock; two threads may do the same work once.
        let mut model = build()?;
        model.normals.shrink_to_fit();
        let model = Arc::new(model);
        // Without its animation it is unposed, which has to change once that arrives.
        if key.frames().iter().any(|&f| f != -1 && self.frame(f).is_none()) {
            return Some(model);
        }
        let mut built = lock(&self.built);
        if built.models.len() >= BUILT {
            let mut ages: Vec<u64> = built.models.values().map(|m| m.1).collect();
            let (_, &mut middle, _) = ages.select_nth_unstable(BUILT / 2);
            built.models.retain(|_, m| m.1 > middle);
        }
        let clock = built.clock;
        built.models.insert(key, (model.clone(), clock));
        Some(model)
    }

    /// A loc at ground level. If it shares light with its neighbours it is not lit yet.
    /// Angles from 4 mean mirrored.
    pub(crate) fn loc(&self, config: &Configs, id: u16, shape: u8, angle: u8, frame: i32) -> Option<Arc<Model>> {
        let kind = config.locs.get(id as usize)?;
        self.built(Key::Loc { id, shape, angle, frame }, || {
            let part = |id: u16| {
                let mut model = self.model(id)?;
                if kind.mirror != (angle > 3) {
                    model.mirror();
                }
                Some(model)
            };
            let mut model = if kind.has_shapes {
                part(kind.models.iter().find(|m| m.1 == shape)?.0)?
            } else {
                if shape != 10 || kind.models.is_empty() {
                    return None;
                }
                let parts: Vec<_> = kind.models.iter().map(|m| part(m.0)).collect();
                join(parts.into_iter().collect::<Option<_>>()?)
            };
            if frame != -1 {
                model.prepare_anim();
                model.animate(self.frame(frame), None, &[]);
            }
            for _ in 0..angle & 3 {
                model.rotate90();
            }
            for &(from, to) in &kind.recol {
                model.recolour(from, to);
            }
            model.resize(kind.resizex, kind.resizey, kind.resizez);
            model.translate(kind.offsetx, kind.offsety, kind.offsetz);
            let light = LOC_LIGHT.plus(kind.ambient, kind.contrast * 5);
            if kind.sharelight {
                model.light_later(light);
            } else {
                model.light(light);
                if kind.raiseobject == 1 && !kind.hillskew {
                    model.raise = model.bounds.above;
                }
            }
            Some(model)
        })
    }

    pub(crate) fn npc(&self, config: &Configs, id: u16) -> Option<Arc<Model>> {
        let kind = config.npcs.get(id as usize)?;
        self.built(Key::Npc(id), || {
            if kind.models.is_empty() {
                return None;
            }
            let mut model = join(self.models(kind.models.iter().copied())?);
            for &(from, to) in &kind.recol {
                model.recolour(from, to);
            }
            model.prepare_anim();
            model.light(BODY_LIGHT.plus(kind.ambient, kind.contrast));
            Some(model)
        })
    }

    pub(crate) fn player(&self, config: &Configs, outfit: Outfit) -> Option<Arc<Model>> {
        self.built(Key::Player(outfit), || {
            let parts: Vec<_> = outfit
                .worn
                .iter()
                .filter_map(|&worn| match worn {
                    0..256 => None,
                    256..512 => self.body_part(config, worn - 256),
                    _ => self.worn(config, worn - 512, outfit.gender),
                })
                .collect();
            let parts: Vec<Model> = parts.into_iter().collect::<Option<_>>()?;
            let mut model = Model::join(&parts.iter().collect::<Vec<_>>());
            dye(&mut model, outfit.colours);
            model.prepare_anim();
            model.light(BODY_LIGHT);
            Some(model)
        })
    }

    /// `None` if there is nothing to draw, `Some(None)` if a model is missing.
    fn body_part(&self, config: &Configs, id: u16) -> Option<Option<Model>> {
        let kind = config.idks.get(id as usize).filter(|k| !k.models.is_empty())?;
        Some(self.models(kind.models.iter().copied()).map(|parts| {
            let mut model = join(parts);
            for (&from, &to) in kind.recol_s.iter().zip(&kind.recol_d).take(6).take_while(|c| *c.0 != 0) {
                model.recolour(from, to);
            }
            model
        }))
    }

    fn worn(&self, config: &Configs, id: u16, gender: u8) -> Option<Option<Model>> {
        let kind = config.objs.get(id as usize)?;
        let (first, second, third, lift) = match gender {
            1 => (kind.womanwear, kind.womanwear2, kind.womanwear3, kind.womanwear_offset),
            _ => (kind.manwear, kind.manwear2, kind.manwear3, kind.manwear_offset),
        };
        if first == -1 {
            return None;
        }
        let ids = [first, second, if second == -1 { -1 } else { third }];
        Some(self.models(ids.into_iter().filter(|&id| id != -1).map(|id| id as u16)).map(|parts| {
            let mut model = join(parts);
            model.translate(0, lift, 0);
            for &(from, to) in &kind.recol {
                model.recolour(from, to);
            }
            model
        }))
    }

    /// An object as it lies on the ground or in an icon. Stacks may look different by size.
    pub fn obj(&self, config: &Configs, id: u16, count: i32) -> Option<Arc<Model>> {
        let id = pile(config, id, count)?;
        let kind = config.objs.get(id as usize)?;
        self.built(Key::Obj(id), || {
            let mut model = self.model(kind.model)?;
            model.resize(kind.resizex, kind.resizey, kind.resizez);
            for &(from, to) in &kind.recol {
                model.recolour(from, to);
            }
            model.light(LOC_LIGHT.plus(kind.ambient, kind.contrast));
            Some(model)
        })
    }

    /// A spot animation raised by `lift`, with how to light it.
    pub(crate) fn spot(&self, config: &Configs, id: u16, frame: i32, lift: i32) -> Option<(Arc<Model>, Light)> {
        let kind = config.spots.get(id as usize)?;
        let model = self.built(Key::Spot { id, frame, lift, lit: false }, || {
            let mut model = self.model(kind.model)?;
            if kind.recol_s[0] != 0 {
                for (&from, &to) in kind.recol_s.iter().zip(&kind.recol_d).take(6) {
                    model.recolour(from, to);
                }
            }
            model.translate(0, -lift, 0);
            if frame != -1 {
                model.prepare_anim();
                model.animate(self.frame(frame), None, &[]);
            }
            model.resize(kind.resizeh, kind.resizev, kind.resizeh);
            Some(model)
        })?;
        Some((model, BODY_LIGHT.plus(kind.ambient, kind.contrast)))
    }

    pub(crate) fn lit_spot(&self, config: &Configs, id: u16, frame: i32, lift: i32) -> Option<Arc<Model>> {
        self.built(Key::Spot { id, frame, lift, lit: true }, || {
            let (model, light) = self.spot(config, id, frame, lift)?;
            let mut model = Model::clone(&model);
            model.light(light);
            Some(model)
        })
    }

    /// A model for an interface, lit. `primary` and `secondary` are animation frames to pose it in,
    /// one after the other, or -1; [`Figure::Design`] ignores them. `None` if there is nothing to
    /// show or a model file is missing, which [`Self::take_wanted`] then lists.
    pub fn figure(&self, config: &Configs, figure: Figure, primary: i32, secondary: i32) -> Option<Arc<Model>> {
        if let Figure::Design { parts, colours, ready_anim } = figure {
            let frame = usize::try_from(ready_anim).ok().and_then(|s| config.seqs.get(s)?.frames.first());
            let primary = frame.map_or(-1, |f| f.frame as i16 as i32);
            return self.built(Key::Figure { figure, primary, secondary: -1 }, || self.design(config, parts, colours, primary));
        }
        self.built(Key::Figure { figure, primary, secondary }, || {
            let mut model = match figure {
                Figure::Model(id) => self.model(id)?,
                Figure::NpcHead(id) => {
                    let kind = config.npcs.get(id as usize).filter(|k| !k.heads.is_empty())?;
                    let mut model = join(self.models(kind.heads.iter().copied())?);
                    for &(from, to) in &kind.recol {
                        model.recolour(from, to);
                    }
                    model
                }
                Figure::Head(outfit) => self.head(config, outfit)?,
                Figure::Object(id) => {
                    let kind = config.objs.get(pile(config, id, 50)? as usize)?;
                    let mut model = self.model(kind.model)?;
                    for &(from, to) in &kind.recol {
                        model.recolour(from, to);
                    }
                    model
                }
                Figure::Design { .. } => return None,
            };
            if primary != -1 || secondary != -1 {
                model.prepare_anim();
                model.animate(self.frame(primary), None, &[]);
                model.animate(self.frame(secondary), None, &[]);
            }
            model.light(LOC_LIGHT);
            Some(model)
        })
    }

    fn design(&self, config: &Configs, parts: [Option<u16>; 7], colours: [u8; 5], frame: i32) -> Option<Model> {
        let parts: Vec<_> = parts.into_iter().flatten().filter_map(|id| self.body_part(config, id)).collect();
        let parts: Vec<Model> = parts.into_iter().collect::<Option<_>>()?;
        let mut model = Model::join(&parts.iter().collect::<Vec<_>>());
        dye(&mut model, colours);
        model.prepare_anim();
        model.animate(self.frame(frame), None, &[]);
        model.light(BODY_LIGHT);
        // The original lights a model again when it shows it, unless its colours are gone.
        if model.colours.is_some() {
            model.light(LOC_LIGHT);
        }
        Some(model)
    }

    fn head(&self, config: &Configs, outfit: Outfit) -> Option<Model> {
        let part = |worn: u16| -> Option<Option<Model>> {
            if worn < 512 {
                let kind = config.idks.get(worn.checked_sub(256)? as usize)?;
                let heads = kind.heads[..5].iter().filter(|&&id| id != -1).map(|&id| id as u16);
                return Some(self.models(heads).map(|parts| {
                    let mut model = Model::join(&parts.iter().collect::<Vec<_>>());
                    kind.recol_s.iter().zip(&kind.recol_d).take(6).take_while(|c| *c.0 != 0).for_each(|c| model.recolour(*c.0, *c.1));
                    model
                }));
            }
            let kind = config.objs.get(worn as usize - 512)?;
            let (first, second) = if outfit.gender == 1 { (kind.womanhead, kind.womanhead2) } else { (kind.manhead, kind.manhead2) };
            if first == -1 {
                return None;
            }
            Some(self.models([first, second].into_iter().filter(|&id| id != -1).map(|id| id as u16)).map(|parts| {
                let mut model = join(parts);
                kind.recol.iter().for_each(|&(from, to)| model.recolour(from, to));
                model
            }))
        };
        let parts: Vec<_> = outfit.worn.iter().filter_map(|&worn| part(worn)).collect();
        let parts: Vec<Model> = parts.into_iter().collect::<Option<_>>()?;
        let mut model = Model::join(&parts.iter().collect::<Vec<_>>());
        dye(&mut model, outfit.colours);
        Some(model)
    }

    /// Shapes a loc to the ground under it, given the heights at the south-west, south-east,
    /// north-east and north-west of its tile.
    pub(crate) fn settle(&self, config: &Configs, id: u16, model: &mut Model, [sw, se, ne, nw]: [i32; 4]) {
        if config.locs.get(id as usize).is_some_and(|l| l.hillskew) {
            model.settle([sw, se, ne, nw]);
        }
    }
}

/// A single part keeps its vertices as they are.
fn join(mut parts: Vec<Model>) -> Model {
    if parts.len() == 1 { parts.remove(0) } else { Model::join(&parts.iter().collect::<Vec<_>>()) }
}

/// The object that shows how a pile of `count` looks.
fn pile(config: &Configs, id: u16, count: i32) -> Option<u16> {
    let kind = config.objs.get(id as usize)?;
    let other = kind.count_obj.iter().rev().find(|c| count > 1 && c.1 != 0 && count >= c.1 as i32);
    Some(other.map_or(id, |o| o.0))
}

/// Applies the colour choices of a player.
fn dye(model: &mut Model, colours: [u8; 5]) {
    for (part, choice) in colours.into_iter().enumerate() {
        let choice = choice as usize;
        if let Some(&colour) = OUTFIT_COLOURS[part].get(choice).filter(|_| choice != 0) {
            model.recolour(OUTFIT_COLOURS[part][0], colour);
            if part == 1 {
                model.recolour(TORSO_DETAIL[0], TORSO_DETAIL[choice]);
            }
        }
    }
}

/// Colour choices for hair, torso, legs, feet and skin. Models use the first of each.
const OUTFIT_COLOURS: [&[u16]; 5] = [
    &[6798, 107, 10283, 16, 4797, 7744, 5799, 4634, 33697, 22433, 2983, 54193],
    &[8741, 12, 64030, 43162, 7735, 8404, 1701, 38430, 24094, 10153, 56621, 4783, 1341, 16578, 35003, 25239],
    &[25238, 8742, 12, 64030, 43162, 7735, 8404, 1701, 38430, 24094, 10153, 56621, 4783, 1341, 16578, 35003],
    &[4626, 11146, 6439, 12, 4758, 10270],
    &[4550, 4537, 5681, 5673, 5790, 6806, 8076, 4574],
];

/// A second torso colour that goes with each choice of the first.
const TORSO_DETAIL: [u16; 16] =
    [9104, 10275, 7595, 3610, 7975, 8526, 918, 38802, 24466, 10145, 58654, 5027, 1457, 16565, 34991, 25486];
