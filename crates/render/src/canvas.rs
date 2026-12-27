/// The drawable part of a [`Canvas`]; `x1` and `y1` are exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clip {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

/// An owned 0xRRGGBB image that everything draws onto.
#[derive(Debug, Clone)]
pub struct Canvas {
    width: i32,
    height: i32,
    pub(crate) pixels: Vec<u32>,
    clip: Clip,
}

/// A source rectangle after clipping: where to start in the source, and how wide a row is.
pub(crate) struct Region {
    pub sx: usize,
    pub sy: usize,
    pub w: usize,
    x: usize,
    y: usize,
    h: usize,
}

/// `src * alpha + dst * (256 - alpha)`, with the source half already multiplied.
#[derive(Clone, Copy)]
struct Tint {
    rb: u32,
    g: u32,
    inv: u32,
}

impl Tint {
    fn new(rgb: u32, alpha: u32) -> Self {
        Tint { rb: (rgb & 0xff00ff) * alpha, g: (rgb & 0xff00) * alpha, inv: 256 - alpha }
    }

    #[inline]
    fn over(self, dst: u32) -> u32 {
        (((dst & 0xff00ff) * self.inv + self.rb) >> 8 & 0xff00ff) | (((dst & 0xff00) * self.inv + self.g) >> 8 & 0xff00)
    }
}

/// Blends two colours; `alpha` is the weight of `src` out of 256.
#[inline]
pub(crate) fn blend(src: u32, dst: u32, alpha: u32) -> u32 {
    Tint::new(src, alpha).over(dst)
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        let (width, height) = (width.min(1 << 14) as i32, height.min(1 << 14) as i32);
        Canvas { width, height, pixels: vec![0; (width * height) as usize], clip: Clip { x0: 0, y0: 0, x1: width, y1: height } }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// Row-major pixels, 0xRRGGBB with a zero top byte.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn into_pixels(self) -> Vec<u32> {
        self.pixels
    }

    pub fn clip(&self) -> Clip {
        self.clip
    }

    /// Restricts 2D drawing. 3D drawing honours only the right and bottom edges, as the original does.
    pub fn set_clip(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        self.clip = Clip { x0: x0.max(0), y0: y0.max(0), x1: x1.min(self.width), y1: y1.min(self.height) };
    }

    pub fn reset_clip(&mut self) {
        self.set_clip(0, 0, self.width, self.height);
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// Clips a rectangle. `inset` shrinks the right and bottom limits; glyphs use 1.
    pub(crate) fn region(&self, x: i32, y: i32, w: i32, h: i32, inset: i32) -> Option<Region> {
        let c = self.clip;
        let (x0, y0) = (x.max(c.x0), y.max(c.y0));
        let x1 = x.saturating_add(w).min(c.x1 - inset);
        let y1 = y.saturating_add(h).min(c.y1 - inset);
        (x0 < x1 && y0 < y1).then(|| Region {
            sx: (x0 - x) as usize,
            sy: (y0 - y) as usize,
            w: (x1 - x0) as usize,
            x: x0 as usize,
            y: y0 as usize,
            h: (y1 - y0) as usize,
        })
    }

    /// The destination rows of a clipped region, top to bottom.
    pub(crate) fn rows(&mut self, r: &Region) -> impl Iterator<Item = &mut [u32]> {
        let (x, w) = (r.x, r.w);
        self.pixels.chunks_exact_mut(self.width as usize).skip(r.y).take(r.h).map(move |row| &mut row[x..x + w])
    }

    /// Clips a `w` by `h` source image and hands each destination row over with its source row.
    pub(crate) fn blit<T>(&mut self, src: &[T], x: i32, y: i32, w: i32, h: i32, inset: i32, mut row: impl FnMut(&mut [u32], &[T])) {
        let Some(r) = self.region(x, y, w, h, inset) else { return };
        for (dst, src) in self.rows(&r).zip(src.chunks_exact(w as usize).skip(r.sy)) {
            row(dst, &src[r.sx..r.sx + r.w]);
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        if let Some(r) = self.region(x, y, w, h, 0) {
            self.rows(&r).for_each(|row| row.fill(rgb));
        }
    }

    /// `alpha` runs from 0 (nothing) to 256 (opaque).
    pub fn fill_rect_trans(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32, alpha: u32) {
        let tint = Tint::new(rgb, alpha.min(256));
        if let Some(r) = self.region(x, y, w, h, 0) {
            self.rows(&r).for_each(|row| row.iter_mut().for_each(|p| *p = tint.over(*p)));
        }
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, rgb: u32) {
        self.fill_rect(x, y, w, 1, rgb);
    }

    pub fn vline(&mut self, x: i32, y: i32, h: i32, rgb: u32) {
        self.fill_rect(x, y, 1, h, rgb);
    }

    pub fn draw_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        self.hline(x, y, w, rgb);
        self.hline(x, y + h - 1, w, rgb);
        self.vline(x, y, h, rgb);
        self.vline(x + w - 1, y, h, rgb);
    }

    pub fn draw_rect_trans(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32, alpha: u32) {
        self.fill_rect_trans(x, y, w, 1, rgb, alpha);
        self.fill_rect_trans(x, y + h - 1, w, 1, rgb, alpha);
        if h >= 3 {
            self.fill_rect_trans(x, y + 1, 1, h - 2, rgb, alpha);
            self.fill_rect_trans(x + w - 1, y + 1, 1, h - 2, rgb, alpha);
        }
    }
}
