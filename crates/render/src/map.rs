//! The map in the corner of the screen: four by four pixels for each tile of a scene.

use crate::canvas::Canvas;
use crate::ground::{FloorColour, Surface, pack_hsl};
use crate::palette::Palette;
use crate::sprite::{IndexedSprite, Sprite};
use crate::terrain::{HIGH_DETAIL_ONLY, LEVELS, VISIBLE_BELOW};
use crate::world::{Square, World, loc_id};
use lc_cache::SIZE;
use lc_cache::config::{Configs, FloType, LocType};

const WIDTH: usize = 512;
const MARGIN: usize = 48;
const WALL: u32 = 0xeeeeee;
/// Walls that do something, which are mostly doors.
const DOOR: u32 = 0xee0000;
/// How brightly the ground is lit.
const LIGHT: i32 = 96;

/// The colour of the ground on the map, before the palette.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum FloorPaint {
    #[default]
    None,
    Hsl(u16),
    Texture(u8),
}

impl FloorPaint {
    pub fn new(surface: Surface) -> Self {
        match surface {
            Surface::Nothing => FloorPaint::None,
            Surface::Colour(_) => FloorPaint::Hsl(surface.lit(LIGHT)),
            Surface::Texture(id) => FloorPaint::Texture(id),
        }
    }

    pub fn overlay(floor: &FloType) -> Self {
        Self::new(match Surface::overlay(floor) {
            Surface::Colour(_) => {
                // Purplish reds have a negative hue, which the map does not wrap around.
                let c = FloorColour::new(floor.colour);
                Surface::Colour(pack_hsl(c.hue.clamp(0, 255), c.saturation, c.lightness))
            }
            other => other,
        })
    }
}

/// How the ground of a tile looks on the map.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Floor {
    under: FloorPaint,
    over: FloorPaint,
    /// Which of the 16 pixels show the overlay, from the lowest bit, by row from the north-west.
    split: u16,
}

/// The pixels that overlays cover, by shape, from 2.
#[rustfmt::skip]
const SPLIT: [[u8; 16]; 11] = [
    [1, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, 0, 1, 1, 1, 1],
    [1, 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0],
    [0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 0, 1, 0, 0, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0],
    [1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 0, 0, 1, 1],
    [1, 1, 1, 1, 1, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 1, 1, 1],
];

impl Floor {
    pub fn whole(paint: FloorPaint) -> Self {
        Floor { under: paint, ..Floor::default() }
    }

    /// `shape` is an overlay shape from 2 to 12.
    pub fn divided(shape: u8, rotation: u8, under: FloorPaint, over: FloorPaint) -> Self {
        let cells = &SPLIT[(shape as usize - 2).min(SPLIT.len() - 1)];
        let split = (0..16).fold(0, |split, i| {
            let (x, y) = (i & 3, i >> 2);
            let from = match rotation & 3 {
                0 => i,
                1 => (3 - x) * 4 + y,
                2 => 15 - i,
                _ => x * 4 + 3 - y,
            };
            split | (cells[from] as u16) << i
        });
        Floor { under, over, split }
    }
}

/// Where the north-west pixel of a tile is.
fn corner(x: usize, z: usize) -> usize {
    (MARGIN + (SIZE - 1 - z) * 4) * WIDTH + MARGIN + x * 4
}

/// The offsets of four pixels along the west, north, east or south edge of a tile.
fn edge(angle: u8) -> [usize; 4] {
    let (start, step) = [(0, WIDTH), (0, 1), (3, WIDTH), (3 * WIDTH, 1)][angle as usize & 3];
    [0, 1, 2, 3].map(|i| start + i * step)
}

fn colour(typecode: i32) -> u32 {
    if typecode > 0 { DOOR } else { WALL }
}

impl World {
    /// Draws the map of a level with its walls and landmarks: 512 by 512 pixels, north up, with 48 of
    /// margin around the scene. `scenes` are the `mapscene` sprites.
    ///
    /// The original varies the shade of the walls and the ground a little each time; this does not.
    pub fn draw_map(&self, palette: &Palette, config: &Configs, level: u8, scenes: &[IndexedSprite]) -> Sprite {
        let mut canvas = Canvas::new(WIDTH, WIDTH);
        let mut averages = [None; 256];
        let mut rgb = |paint: FloorPaint| match paint {
            FloorPaint::None => 0,
            FloorPaint::Hsl(hsl) => palette.rgb(hsl as i32),
            FloorPaint::Texture(id) => *averages[id as usize].get_or_insert_with(|| palette.texture_average(id as usize)),
        };
        self.each_shown(level, |_, square| {
            let Floor { under, over, split } = square.floor;
            let (under, over) = (rgb(under), rgb(over));
            let at = corner(square.x as usize, square.z as usize);
            for (y, row) in canvas.pixels[at..].chunks_mut(WIDTH).take(4).enumerate() {
                for (x, pixel) in row[..4].iter_mut().enumerate() {
                    if split >> (y * 4 + x) & 1 != 0 {
                        *pixel = over;
                    } else if under != 0 {
                        *pixel = under;
                    }
                }
            }
        });
        self.each_shown(level, |index, square| self.draw_locs(&mut canvas, config, scenes, index, square));
        let frame = crate::Frame { width: WIDTH, height: WIDTH, full_width: WIDTH, full_height: WIDTH, ..Default::default() };
        Sprite { frame, pixels: canvas.pixels }
    }

    /// Visits the squares that are seen on a level, some of which belong to the one above.
    fn each_shown(&self, level: u8, mut visit: impl FnMut(usize, &Square)) {
        let level = level as usize;
        if level >= LEVELS {
            return;
        }
        for z in 1..SIZE as i32 - 1 {
            for x in 1..SIZE as i32 - 1 {
                let flags = |level: usize| self.relief.flags.get(level, x, z);
                let here = flags(level) & (VISIBLE_BELOW | HIGH_DETAIL_ONLY) == 0;
                let above = level + 1 < LEVELS && flags(level + 1) & VISIBLE_BELOW != 0;
                for (level, shown) in [(level, here), (level + 1, above)] {
                    if let Some(index) = shown.then(|| self.index(level, x, z)).flatten() {
                        visit(index, &self.squares[index]);
                    }
                }
            }
        }
    }

    fn draw_locs(&self, canvas: &mut Canvas, config: &Configs, scenes: &[IndexedSprite], index: usize, square: &Square) {
        let (x, z) = (square.x as usize, square.z as usize);
        let at = corner(x, z);
        // Draws the landmark of a loc. Returns whether it should have one.
        let landmark = |canvas: &mut Canvas, typecode: i32| {
            let Some(kind) = config.locs.get(loc_id(typecode)).filter(|k| k.mapscene != -1) else { return false };
            if let Some(scene) = usize::try_from(kind.mapscene).ok().and_then(|i| scenes.get(i)) {
                let (x, y) = landmark_place(kind, scene, x as i32, z as i32);
                scene.draw(canvas, x, y);
            }
            true
        };

        if let Some(wall) = &square.wall
            && !landmark(canvas, wall.typecode)
        {
            let mut plot = |offsets: &[usize]| offsets.iter().for_each(|o| canvas.pixels[at + o] = colour(wall.typecode));
            if matches!(wall.shape, 0 | 2) {
                plot(&edge(wall.angle));
            }
            if wall.shape == 2 {
                plot(&edge(wall.angle + 1));
            }
            if wall.shape == 3 {
                plot(&[[0, 3, 3 * WIDTH + 3, 3 * WIDTH][wall.angle as usize & 3]]);
            }
        }
        if let Some(sprite) = self.scenery(index).map(|id| &self.sprites[id as usize])
            && !landmark(canvas, sprite.typecode)
            && sprite.shape == 9
        {
            // The original finds the shape by typecode, and first looks at what else is on the tile.
            let others = [
                square.wall.as_ref().map(|w| w.typecode),
                square.decor.as_ref().map(|d| d.typecode),
                square.floor_decor.as_ref().map(|d| d.typecode),
            ];
            if !others.contains(&Some(sprite.typecode)) {
                for i in 0..4 {
                    let row = if sprite.angle & 1 == 0 { 3 - i } else { i };
                    canvas.pixels[at + row * WIDTH + i] = colour(sprite.typecode);
                }
            }
        }
        if let Some(decor) = &square.floor_decor {
            landmark(canvas, decor.typecode);
        }
    }

    /// The symbols to show on the map of a level, as (`mapfunction` sprite, x, z).
    ///
    /// The original moves some of them a few tiles at random; these are where they belong.
    pub fn map_functions(&self, config: &Configs, level: u8) -> Vec<(u8, u8, u8)> {
        let tiles = (0..SIZE as i32).flat_map(|x| (0..SIZE as i32).map(move |z| (x, z)));
        let squares = tiles.filter_map(|(x, z)| self.index(level as usize, x, z)).map(|i| &self.squares[i]);
        let symbols = squares.filter_map(|square| {
            let kind = config.locs.get(loc_id(square.floor_decor.as_ref()?.typecode))?;
            Some((u8::try_from(kind.mapfunction).ok()?, square.x, square.z))
        });
        symbols.collect()
    }
}

/// Centres a landmark on a loc, which reaches north and east from its tile.
fn landmark_place(kind: &LocType, scene: &IndexedSprite, x: i32, z: i32) -> (i32, i32) {
    let (width, length) = (kind.width as i32, kind.length as i32);
    let margin = MARGIN as i32;
    (
        margin + x * 4 + (width * 4 - scene.frame.width as i32) / 2,
        margin + (SIZE as i32 - z - length) * 4 + (length * 4 - scene.frame.height as i32) / 2,
    )
}
