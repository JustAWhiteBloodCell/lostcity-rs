use crate::canvas::{Canvas, blend};
use lc_io::{JagFile, Reader};

/// The header fields that both sprite kinds share. `full_*` is the size before empty borders were cropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub offset_x: i32,
    pub offset_y: i32,
    pub full_width: usize,
    pub full_height: usize,
}

/// A palette sprite. Index 0 is transparent.
#[derive(Debug, Clone, Default)]
pub struct IndexedSprite {
    pub frame: Frame,
    pub pixels: Vec<u8>,
    pub palette: Vec<u32>,
}

/// A true-colour sprite. Colour 0 is transparent.
#[derive(Debug, Clone, Default)]
pub struct Sprite {
    pub frame: Frame,
    pub pixels: Vec<u32>,
}

/// Reads `w * h` bytes stored either by row (0) or by column (1).
pub(crate) fn read_pixels(dat: &mut Reader, w: usize, h: usize, order: i32) -> Option<Vec<u8>> {
    let raw = dat.gdata(w.checked_mul(h)?);
    if raw.len() != w * h {
        return None;
    }
    match order {
        0 => Some(raw.to_vec()),
        1 => Some((0..w * h).map(|i| raw[i % w * h + i / w]).collect()),
        _ => Some(vec![0; w * h]),
    }
}

/// Moves cropped pixels to their place in the full frame, dividing coordinates by `1 << shift`.
fn uncrop<T: Copy + Default>(pixels: &[T], f: Frame, shift: usize) -> (Vec<T>, Frame) {
    let (w, h) = (f.full_width >> shift, f.full_height >> shift);
    let mut out = vec![T::default(); w * h];
    if f.width > 0 {
        for (y, row) in pixels.chunks_exact(f.width).enumerate() {
            for (x, &p) in row.iter().enumerate() {
                let at = ((x + f.offset_x as usize) >> shift) + ((y + f.offset_y as usize) >> shift) * w;
                if let Some(slot) = out.get_mut(at) {
                    *slot = p;
                }
            }
        }
    }
    (out, Frame { width: w, height: h, offset_x: 0, offset_y: 0, full_width: w, full_height: h })
}

fn hflip<T>(pixels: &mut [T], width: usize) {
    if width > 0 {
        pixels.chunks_exact_mut(width).for_each(<[T]>::reverse);
    }
}

fn vflip<T>(pixels: &mut [T], width: usize) {
    if width > 0 {
        pixels.reverse();
        hflip(pixels, width);
    }
}

impl IndexedSprite {
    /// Decodes sprite number `n` of a group from its `.dat` file and the archive's `index.dat`.
    pub fn decode(dat: &[u8], index: &[u8], n: usize) -> Option<Self> {
        let (mut dat, mut index) = (Reader::new(dat), Reader::new(index));
        index.pos = dat.g2() as usize;
        let (full_width, full_height) = (index.g2() as usize, index.g2() as usize);
        let mut palette = vec![0; index.g1() as usize];
        palette.iter_mut().skip(1).for_each(|c| *c = index.g3() as u32);
        for _ in 0..n {
            index.skip(2);
            let size = (index.g2() * index.g2()) as usize;
            dat.skip(size);
            index.skip(1);
        }
        let (offset_x, offset_y) = (index.g1(), index.g1());
        let (width, height) = (index.g2() as usize, index.g2() as usize);
        let order = index.g1();
        if index.overrun() || dat.overrun() {
            return None;
        }
        let pixels = read_pixels(&mut dat, width, height, order)?;
        Some(IndexedSprite { frame: Frame { width, height, offset_x, offset_y, full_width, full_height }, pixels, palette })
    }

    pub fn load(jag: &JagFile, name: &str, n: usize) -> Option<Self> {
        Self::decode(&jag.read(&format!("{name}.dat")).ok()?, &jag.read("index.dat").ok()?, n)
    }

    /// Restores the borders that were cropped away.
    pub fn trim(&mut self) {
        (self.pixels, self.frame) = uncrop(&self.pixels, self.frame, 0);
    }

    /// Restores the borders and keeps one pixel in four.
    pub fn halve(&mut self) {
        (self.pixels, self.frame) = uncrop(&self.pixels, self.frame, 1);
    }

    pub fn hflip(&mut self) {
        hflip(&mut self.pixels, self.frame.width);
        self.frame.offset_x = self.frame.full_width as i32 - self.frame.width as i32 - self.frame.offset_x;
    }

    pub fn vflip(&mut self) {
        vflip(&mut self.pixels, self.frame.width);
        self.frame.offset_y = self.frame.full_height as i32 - self.frame.height as i32 - self.frame.offset_y;
    }

    /// Adds to each palette channel, saturating.
    pub fn adjust(&mut self, r: i32, g: i32, b: i32) {
        self.palette.iter_mut().for_each(|c| *c = adjust(*c, [r, g, b], 0));
    }

    pub fn draw(&self, canvas: &mut Canvas, x: i32, y: i32) {
        let f = self.frame;
        canvas.blit(&self.pixels, x + f.offset_x, y + f.offset_y, f.width as i32, f.height as i32, 0, |dst, src| {
            for (d, &s) in dst.iter_mut().zip(src) {
                if s != 0 {
                    *d = self.palette.get(s as usize).copied().unwrap_or(0);
                }
            }
        });
    }
}

fn adjust(rgb: u32, by: [i32; 3], min: i32) -> u32 {
    let [r, g, b] = by;
    let channel = |shift: u32, by: i32| (((rgb >> shift & 0xff) as i32 + by).clamp(min, 255) as u32) << shift;
    channel(16, r) | channel(8, g) | channel(0, b)
}

impl Sprite {
    pub fn new(width: usize, height: usize, pixels: Vec<u32>) -> Option<Self> {
        let frame = Frame { width, height, full_width: width, full_height: height, ..Frame::default() };
        (pixels.len() == width * height).then_some(Sprite { frame, pixels })
    }

    /// Decodes sprite number `n` of a group. See [`IndexedSprite::decode`].
    pub fn decode(dat: &[u8], index: &[u8], n: usize) -> Option<Self> {
        let mut src = IndexedSprite::decode(dat, index, n)?;
        // Black is stored as almost black, because 0 means transparent.
        src.palette.iter_mut().skip(1).for_each(|c| *c = (*c).max(1));
        let pixels = src.pixels.iter().map(|&i| src.palette.get(i as usize).copied().unwrap_or(0)).collect();
        Some(Sprite { frame: src.frame, pixels })
    }

    pub fn load(jag: &JagFile, name: &str, n: usize) -> Option<Self> {
        Self::decode(&jag.read(&format!("{name}.dat")).ok()?, &jag.read("index.dat").ok()?, n)
    }

    /// Restores the borders that were cropped away.
    pub fn trim(&mut self) {
        (self.pixels, self.frame) = uncrop(&self.pixels, self.frame, 0);
    }

    pub fn hflip(&mut self) {
        hflip(&mut self.pixels, self.frame.width);
    }

    pub fn vflip(&mut self) {
        vflip(&mut self.pixels, self.frame.width);
    }

    /// Adds to each channel of the visible pixels, saturating.
    pub fn adjust(&mut self, r: i32, g: i32, b: i32) {
        self.pixels.iter_mut().filter(|p| **p != 0).for_each(|p| *p = adjust(*p, [r, g, b], 1));
    }

    fn blit(&self, canvas: &mut Canvas, x: i32, y: i32, row: impl FnMut(&mut [u32], &[u32])) {
        let f = self.frame;
        canvas.blit(&self.pixels, x + f.offset_x, y + f.offset_y, f.width as i32, f.height as i32, 0, row);
    }

    /// Copies every pixel, transparent ones included.
    pub fn draw_opaque(&self, canvas: &mut Canvas, x: i32, y: i32) {
        self.blit(canvas, x, y, |dst, src| dst.copy_from_slice(src));
    }

    pub fn draw(&self, canvas: &mut Canvas, x: i32, y: i32) {
        self.blit(canvas, x, y, |dst, src| {
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = if s == 0 { *d } else { s };
            }
        });
    }

    /// `alpha` runs from 0 (invisible) to 256 (opaque).
    pub fn draw_trans(&self, canvas: &mut Canvas, x: i32, y: i32, alpha: u32) {
        let alpha = alpha.min(256);
        self.blit(canvas, x, y, |dst, src| {
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = if s == 0 { *d } else { blend(s, *d, alpha) };
            }
        });
    }

    /// Draws only where `mask`, which must be as large as the canvas, is 0.
    pub fn draw_masked(&self, canvas: &mut Canvas, x: i32, y: i32, mask: &IndexedSprite) {
        let f = self.frame;
        let Some(r) = canvas.region(x + f.offset_x, y + f.offset_y, f.width as i32, f.height as i32, 0) else { return };
        let left = (x + f.offset_x + r.sx as i32) as usize;
        let top = (y + f.offset_y + r.sy as i32) as usize;
        if (mask.frame.width as i32, mask.pixels.len()) != (canvas.width(), canvas.pixels.len()) {
            return;
        }
        for (i, (dst, src)) in canvas.rows(&r).zip(self.pixels.chunks_exact(f.width).skip(r.sy)).enumerate() {
            let mask = &mask.pixels[(top + i) * mask.frame.width + left..][..r.w];
            for ((d, &s), &m) in dst.iter_mut().zip(&src[r.sx..]).zip(mask) {
                if s != 0 && m == 0 {
                    *d = s;
                }
            }
        }
    }

    /// Draws the sprite turned by `angle` radians about (`anchor_x`, `anchor_y`), which lands in the
    /// middle of the destination rectangle. `zoom` is 256 for natural size.
    ///
    /// `lines` limits each row to a (start, length) span and then copies every pixel; without it the
    /// rectangle is filled and transparent pixels are kept.
    pub fn draw_rotated(&self, canvas: &mut Canvas, rect: [i32; 4], anchor: (i32, i32), angle: f64, zoom: i32, lines: Option<&[(i32, i32)]>) {
        let [x, y, w, h] = rect;
        let sin = ((angle.sin() * 65536.0) as i32).wrapping_mul(zoom) >> 8;
        let cos = ((angle.cos() * 65536.0) as i32).wrapping_mul(zoom) >> 8;
        let (cx, cy) = (-(w / 2), -(h / 2));
        let left = (anchor.0 << 16).wrapping_add(cy.wrapping_mul(sin)).wrapping_add(cx.wrapping_mul(cos));
        let top = (anchor.1 << 16).wrapping_add(cy.wrapping_mul(cos)).wrapping_sub(cx.wrapping_mul(sin));
        for i in 0..h {
            let (start, len) = match lines {
                Some(lines) => lines.get(i as usize).copied().unwrap_or((0, 0)),
                None => (0, w),
            };
            if !(0..canvas.height()).contains(&(y + i)) {
                continue;
            }
            for j in start..start + len {
                let sx = left.wrapping_add(sin.wrapping_mul(i)).wrapping_add(cos.wrapping_mul(j)) >> 16;
                let sy = top.wrapping_add(cos.wrapping_mul(i)).wrapping_sub(sin.wrapping_mul(j)) >> 16;
                let at = sx.wrapping_add(sy.wrapping_mul(self.frame.width as i32));
                // Outside the sprite the original reads `undefined`, which draws black even when keyed.
                let rgb = usize::try_from(at).ok().and_then(|at| self.pixels.get(at)).copied();
                if (rgb != Some(0) || lines.is_some()) && (0..canvas.width()).contains(&(x + j)) {
                    let to = (y + i) * canvas.width() + x + j;
                    canvas.pixels[to as usize] = rgb.unwrap_or(0);
                }
            }
        }
    }
}
