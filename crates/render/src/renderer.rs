//! Per-view state.

use crate::assets::RenderAssets;
use crate::canvas::Canvas;
use crate::draw::{Eye, ModelScratch, Picker};
use crate::mobile::{Mobile, Poser};
use crate::model::Model;
use crate::occlude::Visibility;
use crate::palette::Palette;
use crate::raster::{Pen, Raster};
use crate::replay::Replay;
use crate::tables::Turn;
use crate::walk::{Painter, Walk, WalkScratch};
use crate::world::World;
use lc_cache::{SIZE, config::Configs};
use std::sync::Arc;

/// How a model on its own is turned and placed. Angles are in 2048ths of a turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ObjectView {
    pub pitch: i32,
    pub yaw: i32,
    pub roll: i32,
    /// How far down the camera looks.
    pub eye_pitch: i32,
    /// Position of the model relative to the camera, before the camera is pitched.
    pub at: [i32; 3],
}

/// Where a scene is seen from and what applies to one frame of it.
#[derive(Debug, Clone, Copy, Default)]
pub struct View<'a> {
    /// Position of the camera, in 128ths of a tile. Up is negative.
    pub camera: [i32; 3],
    /// How far down it looks: 128 to 383.
    pub pitch: i32,
    pub yaw: i32,
    /// The highest level to draw; 3 unless something hides the player.
    pub top_level: u8,
    /// The level that mobiles are on.
    pub level: u8,
    /// Where the mouse is on the canvas.
    pub mouse: Option<(i32, i32)>,
    /// Where it was clicked, to find out which tile that is.
    pub click: Option<(i32, i32)>,
    /// The client clock, in 50ths of a second.
    pub cycle: i32,
    /// Player variables, which change how some locs look.
    pub varps: &'a [i32],
}

/// What a view needs to draw: working memory that is reused from frame to frame. Keep one for each
/// thread or view; it holds nothing about the session.
pub struct Renderer {
    pub pen: Pen,
    pub(crate) scratch: ModelScratch,
    pub(crate) poser: Poser,
    picker: Picker,
    walk: WalkScratch,
    placed: Vec<u32>,
    visibility: Option<Arc<Visibility>>,
    replay: Option<Box<Replay>>,
    changed: bool,
}

/// For scenes on a canvas of 512 by 334.
impl Default for Renderer {
    fn default() -> Self {
        Renderer::build(None)
    }
}

impl Renderer {
    /// For scenes on a canvas of the size that `visibility` is for.
    pub fn new(visibility: Arc<Visibility>) -> Self {
        Renderer::build(Some(visibility))
    }

    fn build(visibility: Option<Arc<Visibility>>) -> Self {
        Renderer {
            pen: Pen::default(),
            scratch: ModelScratch::default(),
            poser: Poser::default(),
            picker: Picker::default(),
            walk: WalkScratch::default(),
            placed: Vec::new(),
            visibility,
            replay: None,
            changed: true,
        }
    }

    /// Clears the canvas and draws a scene. Of `mobiles`, those that come first win ties: the
    /// original's order is the own player, NPCs that are always on top, other players, other NPCs,
    /// projectiles and spot animations. Returns the tile that was clicked.
    pub fn draw_world(
        &mut self,
        canvas: &mut Canvas,
        palette: &Palette,
        assets: &RenderAssets,
        config: &Configs,
        world: &mut World,
        view: &View,
        mobiles: &mut [Mobile],
    ) -> Option<(u8, u8)> {
        let limit = SIZE as i32 * 128 - 1;
        let camera = [view.camera[0].clamp(0, limit), view.camera[1], view.camera[2].clamp(0, limit)];
        let (pitch, top) = (view.pitch.clamp(128, 383), view.top_level.min(3));
        let clip = canvas.clip();
        let whole = (clip.x1, clip.y1) == (canvas.width(), canvas.height());
        self.pen.replay = self.replay.take().filter(|r| r.fits(canvas)).or_else(|| Some(Box::new(Replay::new(canvas.width(), canvas.height())))).filter(|_| whole);
        let scrolls = self.pen.scrolls();
        if let Some(replay) = &mut self.pen.replay {
            let pair = |a: i32, b: i32| (a as u32 as u64) << 32 | b as u32 as u64;
            let [textures, brightness] = palette.version();
            replay.begin([pair(camera[0], camera[2]), pair(camera[1], pitch), pair(view.yaw, top as i32), world.version, textures, brightness], scrolls);
        } else {
            canvas.clear();
        }
        self.pen.centre(canvas);
        self.picker.mouse = view.mouse;
        self.picker.picked.clear();
        world.frame += 1;
        world.add_mobiles(config, view.level.min(3), mobiles, &mut self.placed);

        let visibility = self.visibility.get_or_insert_with(Visibility::standard);
        let tiles = visibility.view(pitch, view.yaw);
        self.walk.occlusion.begin(&world.occluders[top as usize], camera, tiles);
        let ((gx, x), (gz, z)) = (Walk::reach(camera[0]), Walk::reach(camera[2]));
        let painter = Painter {
            raster: Raster { canvas, palette, pen: &mut self.pen },
            scratch: &mut self.scratch,
            poser: &mut self.poser,
            picker: &mut self.picker,
            assets,
            config,
            cycle: view.cycle,
            varps: view.varps,
            camera,
            eye: Eye { pitch: Turn::new(pitch), yaw: Turn::new(view.yaw) },
            click: view.click,
            clicked: None,
        };
        let mut walk = Walk { world, mobiles, painter, scratch: &mut self.walk, view: tiles, top_level: top, gx, gz, x, z, left: 0, head: 0, ticket: 0 };
        walk.run();
        let clicked = walk.painter.clicked;
        for &id in self.placed.iter().rev() {
            world.remove_sprite(id);
        }
        self.changed = match self.pen.replay.take() {
            Some(mut replay) => {
                let changed = replay.finish(canvas, palette, &mut self.pen);
                self.replay = Some(replay);
                changed
            }
            None => true,
        };
        clicked
    }

    /// Draws all of the next scene anew, and until then takes less memory.
    /// Returns how far flowing textures were in the last one.
    pub fn forget(&mut self) -> Option<[u8; 2]> {
        self.replay.take().map(|r| r.scrolls())
    }

    /// Whether the last scene looks different from the one before it.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Typecodes of what the mouse was on in the last scene, in drawing order.
    pub fn picked(&self) -> &[i32] {
        &self.picker.picked
    }

    /// Draws a lit model in the middle of the canvas.
    pub fn draw_object(&mut self, canvas: &mut Canvas, palette: &Palette, model: &Model, view: ObjectView) {
        let middle = (canvas.width() / 2, canvas.height() / 2);
        self.draw_object_at(canvas, palette, model, view, middle);
    }

    /// Draws a lit model around a point on the canvas. Of the clip rectangle only the right and
    /// bottom edges hold it back, as in the original.
    pub fn draw_object_at(&mut self, canvas: &mut Canvas, palette: &Palette, model: &Model, view: ObjectView, (x, y): (i32, i32)) {
        (self.pen.origin_x, self.pen.origin_y) = (x, y);
        let mut raster = Raster { canvas, palette, pen: &mut self.pen };
        self.scratch.draw_object(&mut raster, &model.into(), [view.pitch, view.yaw, view.roll], view.eye_pitch, view.at);
    }

    /// Draws a player, NPC, projectile or spot animation in the middle of the canvas. Its position
    /// is ignored.
    pub fn draw_mobile(&mut self, canvas: &mut Canvas, palette: &Palette, assets: &RenderAssets, config: &Configs, mobile: &mut Mobile, view: ObjectView) {
        let Some(posed) = self.poser.pose(assets, config, mobile) else { return };
        self.pen.centre(canvas);
        let mut raster = Raster { canvas, palette, pen: &mut self.pen };
        self.scratch.draw_object(&mut raster, &posed, [view.pitch, view.yaw, view.roll], view.eye_pitch, view.at);
    }
}
