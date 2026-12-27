//! Things that move: players, NPCs, projectiles and spot animations.

use crate::anim::AnimFrame;
use crate::assets::{Outfit, RenderAssets};
use crate::draw::Posed;
use crate::model::Model;
use crate::replay::key;
use lc_cache::config::Configs;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    Npc(u16),
    Player(Outfit),
    /// A player who looks like an NPC.
    Disguise(u16),
}

/// The animations of a body, as sequence ids and indices into them. -1 means none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Motion {
    pub anim: i32,
    pub anim_frame: i32,
    /// The animation shows only when this is 0.
    pub anim_delay: i32,
    /// Standing, turning or walking.
    pub move_anim: i32,
    pub move_anim_frame: i32,
    pub ready_anim: i32,
}

impl Default for Motion {
    fn default() -> Self {
        Motion { anim: -1, anim_frame: 0, anim_delay: 0, move_anim: -1, move_anim_frame: 0, ready_anim: -1 }
    }
}

/// A spot animation on a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BodySpot {
    pub id: u16,
    /// Index into its sequence.
    pub frame: i32,
    pub height: i32,
}

/// A loc drawn as part of a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CarriedLoc {
    pub id: u16,
    pub shape: u8,
    pub angle: u8,
    /// Ground heights at the south-west, south-east, north-east and north-west of its tile.
    pub corners: [i32; 4],
    pub at: [i32; 3],
    /// Where the player is turning to; the loc turns along with it in quarters.
    pub facing: i32,
    /// First and last tile that the two cover together.
    pub min_tile: (i32, i32),
    pub max_tile: (i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Body {
    pub look: Look,
    pub motion: Motion,
    pub spot: Option<BodySpot>,
    pub carried: Option<CarriedLoc>,
    /// Drawn without animation or extras, which the original does to others in a crowd.
    pub still: bool,
    /// The animation reaches into the tile in front.
    pub reaches: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobileKind {
    Body(Body),
    /// `frame` is an index into the sequence of the spot animation, here and below.
    Projectile { id: u16, frame: i32, pitch: i32 },
    Spot { id: u16, frame: i32 },
}

/// Something in the scene for one frame. Positions are in 128ths of a tile within the build area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mobile {
    pub kind: MobileKind,
    pub x: i32,
    /// Ground is at negative heights; up is smaller.
    pub y: i32,
    pub z: i32,
    pub yaw: i32,
    /// Reported when the mouse is on it, if positive.
    pub typecode: i32,
    /// Height of a body without its spot animation, updated when it is drawn. Overlays use it.
    pub height: i32,
    /// Height including everything, updated when drawn and used to tell next time whether it is
    /// hidden. Keep it between frames for exact results.
    pub extent: i32,
}

impl Mobile {
    pub fn new(kind: MobileKind) -> Self {
        Mobile { kind, x: 0, y: 0, z: 0, yaw: 0, typecode: -1, height: 200, extent: 1000 }
    }

    /// Stands for everything that decides what it looks like.
    pub(crate) fn key(&self) -> u64 {
        key(&(self.kind, [self.x, self.y, self.z, self.yaw, self.typecode]))
    }
}

/// The animation frame at a position in a sequence, or -1.
fn frame_at(config: &Configs, seq: i32, index: i32) -> i32 {
    let seq = usize::try_from(seq).ok().and_then(|s| config.seqs.get(s));
    let frame = seq.zip(usize::try_from(index).ok()).and_then(|(s, i)| s.frames.get(i));
    frame.map_or(-1, |f| f.frame as i16 as i32)
}

fn spot_frame(config: &Configs, id: u16, index: i32) -> i32 {
    config.spots.get(id as usize).map_or(-1, |s| frame_at(config, s.anim, index))
}

/// Working memory for posing.
#[derive(Default)]
pub(crate) struct Poser {
    /// A lit model with its vertices moved.
    posed: Model,
    /// The same together with what is attached to it, without and with priorities. Two, because a
    /// single one would have to drop and make that array over and over.
    whole: [Model; 2],
    /// A projectile or spot animation. Lighting it would unshare what `posed` shares with bodies.
    effect: Model,
}

impl Model {
    /// Copies the vertices and transparency of a model, and shares the rest with it. After the first
    /// use this no longer allocates.
    fn copy_from(&mut self, from: &Model) {
        Arc::make_mut(&mut self.x).clone_from(&from.x);
        Arc::make_mut(&mut self.y).clone_from(&from.y);
        Arc::make_mut(&mut self.z).clone_from(&from.z);
        let alpha = Arc::make_mut(self.alpha.get_or_insert_default());
        alpha.clear();
        match &from.alpha {
            Some(a) => alpha.extend_from_slice(a),
            None => alpha.resize(from.faces.len(), 0),
        }
        self.faces.clone_from(&from.faces);
        self.types.clone_from(&from.types);
        self.priorities.clone_from(&from.priorities);
        self.priority = from.priority;
        self.colours.clone_from(&from.colours);
        self.axes.clone_from(&from.axes);
        self.vertex_groups.clone_from(&from.vertex_groups);
        self.face_groups.clone_from(&from.face_groups);
        if !from.shade.is_empty() {
            self.shade.clone_from(&from.shade);
        }
        self.bounds = from.bounds;
    }
}

impl Poser {
    /// Builds what a mobile looks like now, and updates its heights.
    pub fn pose(&mut self, assets: &RenderAssets, config: &Configs, mobile: &mut Mobile) -> Option<Posed<'_>> {
        let (x, y, z) = (mobile.x, mobile.y, mobile.z);
        let posed = match mobile.kind {
            MobileKind::Body(body) => self.body(assets, config, &body, [x, y, z], &mut mobile.height),
            MobileKind::Projectile { id, frame, pitch } => self.spot(assets, config, id, spot_frame(config, id, frame), |m, _| m.rotate_x(pitch)),
            MobileKind::Spot { id, frame } => self.spot(assets, config, id, spot_frame(config, id, frame), |m, angle| {
                (0..angle / 90 % 4).for_each(|_| m.rotate90());
            }),
        }?;
        mobile.extent = posed.bounds.above;
        Some(posed)
    }

    fn spot(&mut self, assets: &RenderAssets, config: &Configs, id: u16, frame: i32, turn: impl Fn(&mut Model, i32)) -> Option<Posed<'_>> {
        let (model, light) = assets.spot(config, id, frame, 0)?;
        self.effect.copy_from(&model);
        turn(&mut self.effect, config.spots[id as usize].angle);
        self.effect.light(light);
        Some((&self.effect).into())
    }

    fn body(&mut self, assets: &RenderAssets, config: &Configs, body: &Body, at: [i32; 3], height: &mut i32) -> Option<Posed<'_>> {
        let m = body.motion;
        let acting = m.anim >= 0 && m.anim_delay == 0;
        let moving = frame_at(config, m.move_anim, m.move_anim_frame);
        let (primary, secondary) = match (acting, body.look) {
            (false, _) => (moving, -1),
            (true, Look::Disguise(_)) => (frame_at(config, m.anim, m.anim_frame), -1),
            (true, _) => (frame_at(config, m.anim, m.anim_frame), if m.move_anim == m.ready_anim { -1 } else { moving }),
        };
        let seq = config.seqs.get(m.anim as usize).filter(|_| acting);
        let mask = seq.map_or(&[][..], |s| &s.walkmerge);

        let mut resize = None;
        let mut large = false;
        let base = match body.look {
            Look::Npc(id) | Look::Disguise(id) => {
                let kind = config.npcs.get(id as usize)?;
                resize = Some((kind.resizeh, kind.resizev));
                large = matches!(body.look, Look::Npc(_)) && kind.size != 1;
                assets.npc(config, id)?
            }
            Look::Player(mut outfit) => {
                // What is held may change during an animation.
                if let Some(seq) = seq {
                    for (slot, held) in [(5, seq.replaceheldleft), (3, seq.replaceheldright)] {
                        if held >= 0 {
                            outfit.worn[slot] = held as u16;
                        }
                    }
                }
                assets.player(config, outfit)?
            }
        };

        let still = body.still && matches!(body.look, Look::Player(_));
        let frame = |id: i32| -> Option<&AnimFrame> { assets.frame(id).filter(|_| !still) };
        self.posed.copy_from(&base);
        self.posed.animate(frame(primary), frame(secondary), mask);
        if let Some((h, v)) = resize {
            self.posed.resize(h, v, h);
        }
        if !still {
            self.posed.fit_cylinder();
        }
        *height = self.posed.bounds.above;
        if body.still {
            return Some(Posed { pick_by_bounds: true, ..(&self.posed).into() });
        }

        let spot = body.spot.filter(|s| s.frame != -1).and_then(|s| assets.lit_spot(config, s.id, spot_frame(config, s.id, s.frame), s.height));
        let carried = body.carried.and_then(|c| {
            let mut model = Model::clone(&*assets.loc(config, c.id, c.shape, c.angle, -1)?);
            assets.settle(config, c.id, &mut model, c.corners);
            model.translate(c.at[0] - at[0], c.at[1] - at[1], c.at[2] - at[2]);
            let quarters = if c.facing % 512 == 0 { (4 - c.facing / 512) & 3 } else { 0 };
            (0..quarters).for_each(|_| model.rotate90());
            Some(model)
        });
        let mut parts = [&self.posed; 3];
        let mut count = 1;
        for extra in [spot.as_deref(), carried.as_ref()].into_iter().flatten() {
            parts[count] = extra;
            count += 1;
        }
        let parts = &parts[..count];
        if count == 1 {
            return Some(Posed { pick_by_bounds: true, ..(&self.posed).into() });
        }
        let whole = &mut self.whole[Model::mixes_priorities(parts) as usize];
        whole.assemble(parts);
        // Large NPCs are picked by their exact shape, but only while something is attached to them.
        Some(Posed { pick_by_bounds: !large, ..(&*whole).into() })
    }
}
