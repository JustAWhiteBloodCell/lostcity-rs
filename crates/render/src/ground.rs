//! Tile surfaces: their shapes and colours.

use lc_cache::config::FloType;

/// The colour of a surface that is not drawn. Lit colours never have the greatest lightness.
pub(crate) const NO_COLOUR: u16 = u16::MAX;
const MAGENTA: i32 = 0xff00ff;

/// A tile with one surface.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuickGround {
    /// South-west, south-east, north-east, north-west.
    pub colours: [u16; 4],
    pub texture: Option<u8>,
    pub flat: bool,
}

/// A tile divided between two surfaces.
#[derive(Debug, Clone)]
pub(crate) struct Ground {
    pub points: Box<[[i32; 3]]>,
    pub faces: Box<[GroundFace]>,
    pub flat: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GroundFace {
    pub corners: [u8; 3],
    pub texture: Option<u8>,
    pub colours: [u16; 3],
}

/// Points by overlay shape, from 2. 1 to 8 go around the edge; the rest are within.
const POINTS: [&[i32]; 11] = [
    &[1, 3, 5, 7],
    &[1, 3, 5, 7, 6],
    &[1, 3, 5, 7, 6],
    &[1, 3, 5, 7, 6],
    &[1, 3, 5, 7, 6],
    &[1, 3, 5, 7, 2, 6],
    &[1, 3, 5, 7, 2, 8],
    &[1, 3, 5, 7, 2, 8],
    &[1, 3, 5, 7, 11, 12],
    &[1, 3, 5, 7, 11, 12],
    &[1, 3, 5, 7, 13, 14],
];

/// Triangles by overlay shape, from 2: whether it belongs to the overlay, and three points.
const FACES: [&[[u8; 4]]; 11] = [
    &[[0, 1, 2, 3], [1, 0, 1, 3]],
    &[[0, 0, 1, 2], [0, 0, 2, 4], [1, 0, 4, 3]],
    &[[0, 0, 1, 4], [0, 0, 4, 3], [1, 1, 2, 4]],
    &[[0, 0, 4, 3], [1, 0, 1, 2], [1, 0, 2, 4]],
    &[[0, 1, 2, 4], [1, 0, 1, 4], [1, 0, 4, 3]],
    &[[0, 4, 1, 2], [0, 4, 2, 5], [1, 0, 4, 5], [1, 0, 5, 3]],
    &[[0, 4, 1, 2], [0, 4, 2, 3], [0, 4, 3, 5], [1, 0, 4, 5]],
    &[[0, 0, 4, 5], [1, 4, 1, 2], [1, 4, 2, 3], [1, 4, 3, 5]],
    &[[0, 0, 1, 5], [0, 1, 4, 5], [0, 1, 2, 4], [1, 0, 5, 3], [1, 5, 4, 3], [1, 4, 2, 3]],
    &[[1, 0, 1, 5], [1, 1, 4, 5], [1, 1, 2, 4], [0, 0, 5, 3], [0, 5, 4, 3], [0, 4, 2, 3]],
    &[[1, 0, 5, 4], [1, 0, 1, 5], [0, 0, 4, 3], [0, 4, 5, 3], [0, 5, 2, 3], [0, 1, 2, 5]],
];

fn is_flat(h: [i32; 4]) -> bool {
    h.iter().all(|&v| v == h[0])
}

impl QuickGround {
    pub fn new(heights: [i32; 4], colours: [u16; 4], texture: Option<u8>) -> Self {
        QuickGround { colours, texture, flat: is_flat(heights) }
    }
}

impl Ground {
    /// Divides a tile. `shape` is an overlay shape from 2 to 12. Heights and colours go around the
    /// corners from the south-west.
    pub fn new(x: i32, z: i32, shape: u8, rotation: u8, heights: [i32; 4], under: [u16; 4], over: [u16; 4], texture: Option<u8>) -> Self {
        let rotation = rotation as i32;
        let shape = (shape as usize - 2).min(POINTS.len() - 1);
        let mut colours = [[0u16; 2]; 6];
        let points = POINTS[shape].iter().zip(&mut colours).map(|(&point, colour)| {
            let point = match point {
                p if p & 1 == 0 && p <= 8 => ((p - rotation * 2 - 1) & 7) + 1,
                p @ 9..=12 => ((p - rotation - 9) & 3) + 9,
                p @ 13..=16 => ((p - rotation - 13) & 3) + 13,
                p => p,
            };
            // Points take their height from a corner, or from the middle of an edge.
            let ((dx, dz), corner, next) = match point {
                1 => ((0, 0), 0, 0),
                2 => ((64, 0), 0, 1),
                3 => ((128, 0), 1, 1),
                4 => ((128, 64), 1, 2),
                5 => ((128, 128), 2, 2),
                6 => ((64, 128), 2, 3),
                7 => ((0, 128), 3, 3),
                8 => ((0, 64), 3, 0),
                9 => ((64, 32), 0, 1),
                10 => ((96, 64), 1, 2),
                11 => ((64, 96), 2, 3),
                12 => ((32, 64), 3, 0),
                13 => ((32, 32), 0, 0),
                14 => ((96, 32), 1, 1),
                15 => ((96, 96), 2, 2),
                _ => ((32, 96), 3, 3),
            };
            let mix = |v: [u16; 4]| ((v[corner] as u32 + v[next] as u32) >> 1) as u16;
            *colour = [mix(under), mix(over)];
            [x * 128 + dx, (heights[corner] + heights[next]) >> 1, z * 128 + dz]
        });
        let points = points.collect();
        let faces = FACES[shape].iter().map(|&[over, a, b, c]| {
            let corners = [a, b, c].map(|p| if p < 4 { ((p as i32 - rotation) & 3) as u8 } else { p });
            GroundFace {
                corners,
                texture: texture.filter(|_| over == 1),
                colours: corners.map(|p| colours[p as usize][over as usize]),
            }
        });
        Ground { points, faces: faces.collect(), flat: is_flat(heights) }
    }
}

/// A floor colour split up for blending.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FloorColour {
    pub hue: i32,
    pub saturation: i32,
    pub lightness: i32,
    /// How colourful it is, which weighs its hue.
    pub chroma: i32,
    pub weighted_hue: i32,
}

impl FloorColour {
    pub fn new(rgb: i32) -> Self {
        let [r, g, b] = [16, 8, 0].map(|shift| (rgb >> shift & 0xff) as f64 / 256.0);
        let (min, max) = (r.min(g).min(b), r.max(g).max(b));
        let l = (min + max) / 2.0;
        let (mut h, mut s) = (0.0, 0.0);
        if min != max {
            s = if l < 0.5 { (max - min) / (max + min) } else { (max - min) / (2.0 - max - min) };
            h = if r == max {
                (g - b) / (max - min)
            } else if g == max {
                (b - r) / (max - min) + 2.0
            } else {
                (r - g) / (max - min) + 4.0
            };
        }
        h /= 6.0;
        let chroma = (if l > 0.5 { (1.0 - l) * s * 512.0 } else { l * s * 512.0 } as i32).max(1);
        FloorColour {
            hue: (h * 256.0) as i32,
            saturation: ((s * 256.0) as i32).clamp(0, 255),
            lightness: ((l * 256.0) as i32).clamp(0, 255),
            chroma,
            weighted_hue: (h * chroma as f64) as i32,
        }
    }
}

/// Packs a colour, washing out light ones.
pub(crate) fn pack_hsl(hue: i32, mut saturation: i32, lightness: i32) -> i32 {
    for limit in [179, 192, 217, 243] {
        if lightness > limit {
            saturation /= 2;
        }
    }
    ((hue / 4) << 10) + ((saturation / 32) << 7) + lightness / 2
}

/// What the ground is covered with, before light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    Nothing,
    Colour(i32),
    Texture(u8),
}

impl Surface {
    pub fn overlay(floor: &FloType) -> Self {
        if floor.texture >= 0 {
            Surface::Texture(floor.texture as u8)
        } else if floor.colour == MAGENTA {
            Surface::Nothing
        } else {
            let c = FloorColour::new(floor.colour);
            Surface::Colour(pack_hsl(c.hue, c.saturation, c.lightness))
        }
    }

    pub fn lit(self, light: i32) -> u16 {
        match self {
            Surface::Nothing => NO_COLOUR,
            Surface::Colour(hsl) => ((hsl & 0xff80) + (light * (hsl & 0x7f) / 128).clamp(2, 126)) as u16,
            Surface::Texture(_) => 127 - light.clamp(0, 127) as u16,
        }
    }

    pub fn texture(self) -> Option<u8> {
        if let Surface::Texture(id) = self { Some(id) } else { None }
    }
}

/// Average colours of the ground textures, drawn instead of them in low detail.
pub(crate) fn average_colour(texture: u8) -> i32 {
    match texture {
        1 => 39248,
        3 => 4643,
        15 => 43086,
        23 => 8602,
        25 => 28992,
        31 => 5056,
        46 => 3131,
        _ => 41,
    }
}

/// An average colour at the darkness of a texture.
pub(crate) fn shaded_average(hsl: i32, darkness: i32) -> i32 {
    (hsl & 0xff80) + ((127 - darkness) * (hsl & 0x7f) / 160).clamp(2, 126)
}
