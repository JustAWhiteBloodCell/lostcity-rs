//! Triangle filling. Every formula here is exact: rounding, clipping order and the overlap between
//! neighbouring triangles decide which pixels a scene ends up with.

use crate::canvas::Canvas;
use crate::palette::{Palette, TEXTURES, Texels};
use crate::replay::{FLOWING, Replay};
use crate::tables::{SPAN_RECIPROCAL, div};

/// Screen corners of a triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Triangle {
    pub x: [i32; 3],
    pub y: [i32; 3],
}

impl Triangle {
    /// Clockwise on screen, which is the side that gets drawn.
    #[inline]
    pub(crate) fn faces_viewer(&self) -> bool {
        let ([xa, xb, xc], [ya, yb, yc]) = (self.x, self.y);
        let cross = xa.wrapping_sub(xb).wrapping_mul(yc.wrapping_sub(yb));
        cross.wrapping_sub(ya.wrapping_sub(yb).wrapping_mul(xc.wrapping_sub(xb))) > 0
    }

    /// Whether the point lies within the bounding box, edges included.
    pub(crate) fn box_contains(&self, x: i32, y: i32) -> bool {
        let within = |v: i32, c: [i32; 3]| c.iter().any(|&c| v >= c) && c.iter().any(|&c| v <= c);
        within(y, self.y) && within(x, self.x)
    }

    #[inline]
    pub(crate) fn leaves(&self, right: i32) -> bool {
        self.x.iter().any(|&x| x < 0 || x > right)
    }
}

/// View-space corners that span a texture: its origin and the ends of its two axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexturePlane {
    pub origin: [i32; 3],
    pub u: [i32; 3],
    pub v: [i32; 3],
}

/// Drawing state that outlives a triangle.
pub struct Pen {
    /// Where the view axis meets the canvas.
    pub origin_x: i32,
    pub origin_y: i32,
    /// 0 is opaque, 255 nearly invisible. Textures ignore it.
    pub transparency: u8,
    /// Shades every pixel instead of every fourth. The original does so only for item icons.
    pub smooth: bool,
    /// Rows by which each texture has scrolled, in 128ths of its height.
    scroll: [u8; TEXTURES],
    pub(crate) drawn: [bool; TEXTURES],
    /// Rows to draw, from the first up to before the last.
    pub(crate) rows: (i32, i32),
    /// Where triangles go instead of the canvas, while there is one.
    pub(crate) replay: Option<Box<Replay>>,
}

impl Default for Pen {
    fn default() -> Self {
        Pen { origin_x: 0, origin_y: 0, transparency: 0, smooth: false, scroll: [0; TEXTURES], drawn: [false; TEXTURES], rows: Pen::ALL_ROWS, replay: None }
    }
}

impl Pen {
    pub(crate) const ALL_ROWS: (i32, i32) = (0, i32::MAX);

    pub fn new(canvas: &Canvas) -> Self {
        let mut pen = Pen::default();
        pen.centre(canvas);
        pen
    }

    /// Aims the view axis at the middle of the canvas.
    pub fn centre(&mut self, canvas: &Canvas) {
        (self.origin_x, self.origin_y) = (canvas.width() / 2, canvas.height() / 2);
    }

    /// How far the flowing textures are.
    pub fn scrolls(&self) -> [u8; 2] {
        FLOWING.map(|id| self.scroll[id])
    }

    pub fn set_scrolls(&mut self, scrolls: [u8; 2]) {
        FLOWING.iter().zip(scrolls).for_each(|(&id, scroll)| self.scroll[id] = scroll);
    }

    /// Copies something from the last frame, if it is sure to look the same.
    pub(crate) fn reuse(&mut self, key: u64, mouse: Option<(i32, i32)>) -> bool {
        let Some((transparency, flows)) = self.replay.as_mut().and_then(|r| r.reuse(key, mouse)) else { return false };
        self.transparency = transparency.unwrap_or(self.transparency);
        for (i, id) in FLOWING.into_iter().enumerate() {
            self.drawn[id] |= flows >> i & 1 != 0;
        }
        true
    }

    /// Starts on something that can be told apart by a key.
    pub(crate) fn open(&mut self, key: u64) {
        if let Some(replay) = &mut self.replay {
            replay.open(key);
        }
    }

    /// Ends it. `fixed` is whether only the key and the camera decide what it looks like, and `pick`
    /// the area in which the mouse may be on it. `sets` is whether it set the transparency; if it drew
    /// anything, it did.
    pub(crate) fn close(&mut self, pick: Option<[i32; 4]>, fixed: bool, sets: bool) {
        let transparency = self.transparency;
        if let Some(replay) = &mut self.replay {
            replay.close(pick, fixed, transparency, sets);
        }
    }

    /// Moves the water and lava textures on, if they were drawn since the last call.
    pub fn animate_textures(&mut self, ticks: u32, palette: &Palette) {
        for id in FLOWING {
            if std::mem::take(&mut self.drawn[id]) && !palette.low_detail() {
                let rows = palette.source_height(id).map_or(0, |h| 128 / h.max(1) as u32);
                self.scroll[id] = (self.scroll[id] as u32).wrapping_add(ticks.wrapping_mul(2 * rows)) as u8 & 0x7f;
            }
        }
    }
}

pub struct Raster<'a> {
    pub canvas: &'a mut Canvas,
    pub palette: &'a Palette,
    pub pen: &'a mut Pen,
}

/// Interpolated values down one side, x first.
type Edge<const N: usize> = [i32; N];

#[inline(always)]
fn step<const N: usize>(value: &mut Edge<N>, by: &Edge<N>, rows: i32) {
    for (v, s) in value.iter_mut().zip(by) {
        *v = v.wrapping_add(s.wrapping_mul(rows));
    }
}

/// Walks a triangle from top to bottom and calls `span(row, left, right)` for each row in
/// `0..bottom` that is also one of `wanted`. `at` holds the corner values as fixed point.
#[inline(always)]
fn walk<const N: usize>(mut y: [i32; 3], at: [Edge<N>; 3], bottom: i32, wanted: (i32, i32), mut span: impl FnMut(i32, &Edge<N>, &Edge<N>)) {
    let slope = |from: usize, to: usize| -> Edge<N> {
        std::array::from_fn(|k| div(at[to][k].wrapping_sub(at[from][k]), y[to].wrapping_sub(y[from])))
    };
    let (ab, bc, ca) = (slope(0, 1), slope(1, 2), slope(2, 0));
    // Rotate the corners so that p is the topmost; the first of equals wins.
    let (p, q, r, pq, qr, pr) = if y[0] <= y[1] && y[0] <= y[2] {
        (0, 1, 2, ab, bc, ca)
    } else if y[1] <= y[2] {
        (1, 2, 0, bc, ca, ab)
    } else {
        (2, 0, 1, ca, ab, bc)
    };
    if y[p] >= bottom {
        return;
    }
    y = y.map(|y| y.min(bottom));
    // One side is a single long edge; the other bends at the middle corner m.
    let q_first = y[q] < y[r];
    let (m, end, long_by, upper_by) = if q_first { (q, r, pr, pq) } else { (r, q, pq, pr) };
    let (mut long, mut upper, mut lower) = (at[p], at[p], at[m]);
    for (edge, by, corner) in [(&mut long, &long_by, p), (&mut upper, &upper_by, p), (&mut lower, &qr, m)] {
        if y[corner] < 0 {
            step(edge, by, y[corner].wrapping_neg());
        }
    }
    y = y.map(|y| y.max(0));

    let long_left = if q_first {
        if y[p] != y[m] || p == 2 { long_by[0] < upper_by[0] } else { long_by[0] > qr[0] }
    } else if p == 0 && y[p] == y[m] {
        qr[0] <= long_by[0]
    } else {
        upper_by[0] >= long_by[0]
    };
    for (rows, bend, bend_by) in [(y[p]..y[m], &mut upper, &upper_by), (y[m]..y[end], &mut lower, &qr)] {
        if rows.is_empty() {
            continue;
        }
        let skip = (wanted.0.min(rows.end) - rows.start).max(0);
        if skip > 0 {
            step(&mut long, &long_by, skip);
            step(bend, bend_by, skip);
        }
        for row in rows.start + skip..rows.end.min(wanted.1) {
            if long_left {
                span(row, &long, bend);
            } else {
                span(row, bend, &long);
            }
            step(&mut long, &long_by, 1);
            step(bend, bend_by, 1);
        }
    }
}

/// Mixes `rgb`, already scaled by its own weight, with the pixels under it.
///
/// The original evaluates `dst[off++] = rgb + dst[off]`, which reads the pixel to the right of the
/// one it writes. That is visible, so it is kept: `dst` has one more element than is drawn.
#[inline(always)]
fn mix(dst: &mut [u32], rgb: u32, alpha: u32) {
    for i in 1..dst.len() {
        let under = dst[i];
        dst[i - 1] = rgb + (((under & 0xff00ff) * alpha) >> 8 & 0xff00ff) + (((under & 0xff00) * alpha) >> 8 & 0xff00);
    }
}

fn weigh(rgb: u32, alpha: u32) -> u32 {
    (((rgb & 0xff00ff) * (256 - alpha)) >> 8 & 0xff00ff) + (((rgb & 0xff00) * (256 - alpha)) >> 8 & 0xff00)
}

/// Draws a transparent span, asking `colour` for each run of `run` pixels.
fn mix_runs(pixels: &mut [u32], start: usize, len: usize, run: usize, alpha: u32, mut colour: impl FnMut() -> u32) {
    // The last pixel of the canvas has no right neighbour and blends with black.
    let short = start + len >= pixels.len();
    let mut at = start;
    let end = start + len - short as usize;
    while at < start + len {
        let rgb = weigh(colour(), alpha);
        let stop = (at + run).min(end);
        if at < stop {
            mix(&mut pixels[at..=stop], rgb, alpha);
        }
        if stop < (at + run).min(start + len) {
            pixels[stop] = rgb;
        }
        at += run;
    }
}

impl Raster<'_> {
    fn right(&self) -> i32 {
        self.canvas.clip().x1 - 1
    }

    /// Whether a triangle needs horizontal clipping.
    pub(crate) fn needs_clip(&self, t: &Triangle) -> bool {
        t.leaves(self.right())
    }

    pub fn flat(&mut self, t: &Triangle, rgb: u32) {
        let clip = self.needs_clip(t);
        self.flat_clip(t, rgb, clip);
    }

    /// Interpolates packed HSL colours between the corners.
    pub fn gouraud(&mut self, t: &Triangle, hsl: [i32; 3]) {
        let clip = self.needs_clip(t);
        self.gouraud_clip(t, hsl, clip);
    }

    /// `shade` runs from 0 (lit) to 127 (dark) at each corner.
    pub fn textured(&mut self, t: &Triangle, shade: [i32; 3], plane: &TexturePlane, texture: usize) {
        let clip = self.needs_clip(t);
        self.textured_clip(t, shade, plane, texture, clip);
    }

    pub(crate) fn flat_clip(&mut self, t: &Triangle, rgb: u32, clip: bool) {
        if let Some(replay) = &mut self.pen.replay {
            return replay.flat(t, rgb, self.pen.transparency, clip);
        }
        let rows = self.pen.rows;
        let (width, right, bottom) = (self.canvas.width(), self.right(), self.canvas.clip().y1);
        let alpha = self.pen.transparency as u32;
        let pixels = &mut self.canvas.pixels[..];
        walk(t.y, t.x.map(|x| [x << 16]), bottom, rows, |y, &[l], &[r]| {
            let (mut l, mut r) = (l >> 16, r >> 16);
            if clip {
                (l, r) = (l.max(0), r.min(right));
            }
            let Some((start, len)) = in_canvas(width, y, l, r) else { return };
            if alpha == 0 {
                pixels[start..start + len].fill(rgb);
            } else {
                mix_runs(pixels, start, len, len, alpha, || rgb);
            }
        });
    }

    pub(crate) fn gouraud_clip(&mut self, t: &Triangle, hsl: [i32; 3], clip: bool) {
        if let Some(replay) = &mut self.pen.replay {
            return replay.gouraud(t, hsl, self.pen.transparency, clip);
        }
        let rows = self.pen.rows;
        let (width, right, bottom) = (self.canvas.width(), self.right(), self.canvas.clip().y1);
        let alpha = self.pen.transparency as u32;
        let (palette, run) = (self.palette, if self.pen.smooth { 1 } else { 4 });
        let pixels = &mut self.canvas.pixels[..];
        let at = std::array::from_fn(|i| [t.x[i] << 16, hsl[i] << 15]);
        walk(t.y, at, bottom, rows, |y, &[l, cl], &[r, cr]| {
            let (mut l, mut r, mut colour, to) = (l >> 16, r >> 16, cl >> 7, cr >> 7);
            if l >= r {
                return;
            }
            // Per pixel when smooth or clipped, else per run.
            let mut by = 0;
            if (clip || run == 1)
                && (run == 1 || r - l > 3) {
                    by = to.wrapping_sub(colour).wrapping_div(r - l);
                }
            if clip {
                r = r.min(right);
                if l < 0 {
                    colour = colour.wrapping_sub(l.wrapping_mul(by));
                    l = 0;
                }
            }
            let Some((start, len)) = in_canvas(width, y, l, r) else { return };
            if run == 4 {
                by = if clip {
                    by << 2
                } else {
                    let reciprocal = SPAN_RECIPROCAL.get(len >> 2).copied().unwrap_or(0);
                    to.wrapping_sub(colour).wrapping_mul(reciprocal) >> 15
                };
            }
            let next = || {
                let rgb = palette.rgb(colour >> 8);
                colour = colour.wrapping_add(by);
                rgb
            };
            if alpha == 0 {
                fill_runs(&mut pixels[start..start + len], run, next);
            } else {
                mix_runs(pixels, start, len, run, alpha, next);
            }
        });
    }

    pub(crate) fn textured_clip(&mut self, t: &Triangle, shade: [i32; 3], plane: &TexturePlane, texture: usize, clip: bool) {
        let palette = self.palette;
        let Some(texels) = palette.texture(texture) else { return };
        self.pen.drawn[texture] = true;
        if let Some(replay) = &mut self.pen.replay {
            return replay.textured(t, shade, plane, texture, clip);
        }
        let scroll = (self.pen.scroll[texture] as i32) << 7;
        match (palette.low_detail(), texels.opaque) {
            (false, true) => self.texture_kind::<128, true>(t, shade, plane, texels, scroll, clip),
            (false, false) => self.texture_kind::<128, false>(t, shade, plane, texels, scroll, clip),
            (true, true) => self.texture_kind::<64, true>(t, shade, plane, texels, 0, clip),
            (true, false) => self.texture_kind::<64, false>(t, shade, plane, texels, 0, clip),
        }
    }

    fn texture_kind<const SIZE: i32, const OPAQUE: bool>(
        &mut self,
        t: &Triangle,
        shade: [i32; 3],
        plane: &TexturePlane,
        texels: &Texels,
        scroll: i32,
        clip: bool,
    ) {
        let (width, right, bottom) = (self.canvas.width(), self.right(), self.canvas.clip().y1);
        let (origin_x, origin_y, rows) = (self.pen.origin_x, self.pen.origin_y, self.pen.rows);
        let pixels = &mut self.canvas.pixels[..];
        let texture = Gradients::new(plane);
        let at = std::array::from_fn(|i| [t.x[i] << 16, shade[i] << 16]);
        walk(t.y, at, bottom, rows, |y, &[l, sl], &[r, sr]| {
            let (mut l, mut r, mut shade, to) = (l >> 16, r >> 16, sl >> 8, sr >> 8);
            if l >= r {
                return;
            }
            
            let shade_by = if clip {
                let by = to.wrapping_sub(shade).wrapping_div(r - l);
                r = r.min(right);
                if l < 0 {
                    shade = shade.wrapping_sub(l.wrapping_mul(by));
                    l = 0;
                }
                by << 12
            } else {
                let reciprocal = SPAN_RECIPROCAL.get(((r - l) >> 3) as usize).copied().unwrap_or(0);
                to.wrapping_sub(shade).wrapping_mul(reciprocal) >> 6
            };
            let Some((start, len)) = in_canvas(width, y, l, r) else { return };
            let uvw = texture.at(l - origin_x, y - origin_y);
            texture_span::<SIZE, OPAQUE>(&mut pixels[start..start + len], texels, uvw, texture.across, scroll, shade << 9, shade_by);
        });
    }
}

/// The index of the first pixel and the number of pixels of `l..r` in row `y`.
#[inline(always)]
fn in_canvas(width: i32, y: i32, l: i32, r: i32) -> Option<(usize, usize)> {
    (l >= 0 && l < r && r <= width).then(|| ((y * width + l) as usize, (r - l) as usize))
}

#[inline(always)]
fn fill_runs(dst: &mut [u32], run: usize, mut next: impl FnMut() -> u32) {
    if run == 1 {
        dst.iter_mut().for_each(|p| *p = next());
        return;
    }
    let (chunks, rest) = dst.as_chunks_mut::<4>();
    for chunk in chunks {
        chunk.fill(next());
    }
    if !rest.is_empty() {
        rest.fill(next());
    }
}

/// Homogeneous texture coordinates (u, v, w) as linear functions of the screen position.
struct Gradients {
    centre: [i32; 3],
    /// Change over eight pixels to the right.
    across: [i32; 3],
    down: [i32; 3],
}

impl Gradients {
    fn new(p: &TexturePlane) -> Self {
        let sub = |a: [i32; 3], b: [i32; 3]| -> [i32; 3] { std::array::from_fn(|i| a[i].wrapping_sub(b[i])) };
        let (o, vertical, horizontal) = (p.origin, sub(p.origin, p.u), sub(p.v, p.origin));
        let cross = |a: [i32; 3], b: [i32; 3], i: usize, j: usize| a[i].wrapping_mul(b[j]).wrapping_sub(a[j].wrapping_mul(b[i]));
        let planes = [(horizontal, o), (vertical, o), (horizontal, vertical)];
        Gradients {
            centre: planes.map(|(a, b)| cross(a, b, 0, 1) << 14),
            across: planes.map(|(a, b)| cross(a, b, 1, 2) << 8),
            down: planes.map(|(a, b)| cross(a, b, 2, 0) << 5),
        }
    }

    #[inline(always)]
    fn at(&self, dx: i32, dy: i32) -> [i32; 3] {
        std::array::from_fn(|i| {
            self.centre[i].wrapping_add(self.down[i].wrapping_mul(dy)).wrapping_add((self.across[i] >> 3).wrapping_mul(dx))
        })
    }
}

/// Divides by depth every eighth pixel and interpolates between, which is what the original does
/// to be fast, and also what makes its textures wobble.
#[inline(always)]
fn texture_span<const SIZE: i32, const OPAQUE: bool>(
    dst: &mut [u32],
    texels: &Texels,
    mut uvw: [i32; 3],
    across: [i32; 3],
    scroll: i32,
    mut shade: i32,
    shade_by: i32,
) {
    // Coordinates carry 7 (or 6) fraction bits, and the shade picks one of four copies of the texels.
    let (bits, depth_shift, max) = if SIZE == 128 { (7, 14, 16256) } else { (6, 12, 4032) };
    let project = |uvw: [i32; 3], min: i32, old: (i32, i32)| {
        let w = uvw[2] >> depth_shift;
        if w == 0 { old } else { (uvw[0].wrapping_div(w).clamp(min, max), uvw[1].wrapping_div(w)) }
    };
    let advance = |uvw: &mut [i32; 3]| {
        for (c, by) in uvw.iter_mut().zip(across) {
            *c = c.wrapping_add(by);
        }
    };
    let data = &texels.data[..(SIZE * SIZE * 4) as usize];
    let row_mask = (SIZE - 1) << bits;

    let (mut u, mut v) = project(uvw, 0, (0, 0));
    advance(&mut uvw);
    let mut next = project(uvw, 7, (0, 0));
    for block in dst.chunks_mut(8) {
        let (u_by, v_by) = (next.0.wrapping_sub(u) >> 3, next.1.wrapping_sub(v) >> 3);
        u += if SIZE == 128 { shade & 0x600000 } else { shade >> 3 & 0xc0000 };
        v = v.wrapping_sub(scroll);
        let dim = (shade >> 23) as u32;
        for p in block {
            let at = (v & row_mask) + (u >> bits);
            let rgb = data.get(at as usize).copied().unwrap_or(0).wrapping_shr(dim);
            if OPAQUE || rgb != 0 {
                *p = rgb;
            }
            u += u_by;
            v = v.wrapping_add(v_by);
        }
        (u, v) = next;
        advance(&mut uvw);
        next = project(uvw, 7, next);
        shade = shade.wrapping_add(shade_by);
    }
}
