use crate::canvas::{Canvas, blend};
use crate::sprite::read_pixels;
use lc_io::{JagFile, Reader};

#[derive(Clone, Copy, Default)]
struct Glyph {
    /// Start of the mask in [`Font::masks`].
    at: usize,
    width: usize,
    height: usize,
    x: i32,
    y: i32,
    advance: i32,
}

/// A bitmap font. Text is Latin-1; other characters take no space and draw nothing.
pub struct Font {
    glyphs: Vec<Glyph>,
    masks: Vec<u8>,
    /// Distance from the top of the tallest ASCII glyph to the baseline.
    pub height: i32,
}

/// The `java.util.Random` generator, which jitters text drawn with [`Font::draw_jittered`].
struct JavaRandom(u64);

impl JavaRandom {
    fn new(seed: i64) -> Self {
        JavaRandom((seed as u64 ^ 0x5_deec_e66d) & ((1 << 48) - 1))
    }

    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(0x5_deec_e66d).wrapping_add(0xb) & ((1 << 48) - 1);
        (self.0 >> 16) as i32
    }
}

/// How [`Font::draw_wave`] moves each letter of animated chat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wave {
    Vertical,
    Both,
    /// Fades out as the number of ticks since the message grows.
    Shake { age: i32 },
}

enum Piece {
    Char(u8),
    Tag([char; 3]),
}

/// Splits text into characters and `@abc@` colour tags.
fn pieces(text: &str) -> impl Iterator<Item = Piece> {
    let mut chars = text.chars();
    std::iter::from_fn(move || {
        loop {
            let c = chars.next()?;
            let mut ahead = chars.clone();
            if c == '@'
                && let (Some(a), Some(b), Some(c), Some('@')) = (ahead.next(), ahead.next(), ahead.next(), ahead.next())
            {
                chars = ahead;
                return Some(Piece::Tag([a, b, c]));
            }
            if let Ok(c) = u8::try_from(c as u32) {
                return Some(Piece::Char(c));
            }
        }
    })
}

fn tag_colour(tag: [char; 3]) -> Option<u32> {
    Some(match tag {
        ['r', 'e', 'd'] => 0xff0000,
        ['g', 'r', 'e'] => 0x00ff00,
        ['b', 'l', 'u'] => 0x0000ff,
        ['y', 'e', 'l'] => 0xffff00,
        ['c', 'y', 'a'] => 0x00ffff,
        ['m', 'a', 'g'] => 0xff00ff,
        ['w', 'h', 'i'] => 0xffffff,
        ['b', 'l', 'a'] => 0x000000,
        ['l', 'r', 'e'] => 0xff9040,
        ['d', 'r', 'e'] => DARK_RED,
        ['d', 'b', 'l'] => 0x000080,
        ['o', 'r', '1'] => 0xffb000,
        ['o', 'r', '2'] => 0xff7000,
        ['o', 'r', '3'] => 0xff3000,
        ['g', 'r', '1'] => 0xc0ff00,
        ['g', 'r', '2'] => 0x80ff00,
        ['g', 'r', '3'] => 0x40ff00,
        _ => return None,
    })
}

const DARK_RED: u32 = 0x800000;

impl Font {
    /// `quill` fonts take the width of a space from `I` instead of `i`.
    pub fn load(jag: &JagFile, name: &str, quill: bool) -> Option<Self> {
        Self::decode(&jag.read(&format!("{name}.dat")).ok()?, &jag.read("index.dat").ok()?, quill)
    }

    pub fn decode(dat: &[u8], index: &[u8], quill: bool) -> Option<Self> {
        let (mut dat, mut index) = (Reader::new(dat), Reader::new(index));
        index.pos = dat.g2() as usize + 4;
        let colours = index.g1() as usize;
        index.skip(colours.saturating_sub(1) * 3);

        let mut font = Font { glyphs: Vec::with_capacity(256), masks: Vec::new(), height: 0 };
        for c in 0..256 {
            index.skip(1); // the stored x offset is replaced below
            let y = index.g1();
            let (width, height) = (index.g2() as usize, index.g2() as usize);
            let order = index.g1();
            let mask = read_pixels(&mut dat, width, height, order)?;
            if c < 128 {
                font.height = font.height.max(height as i32);
            }
            // A side column that is nearly empty needs no extra spacing.
            let sparse = |x: usize| {
                let ink: Option<i32> = (height / 7..height).map(|y| if width > 0 { Some(mask[x + y * width] as i8 as i32) } else { None }).sum();
                ink.is_some_and(|ink| ink <= height as i32 / 7)
            };
            let (left, right) = (sparse(0), sparse(width.wrapping_sub(1)));
            let advance = width as i32 + 2 - left as i32 - right as i32;
            font.glyphs.push(Glyph { at: font.masks.len(), width, height, x: !left as i32, y, advance });
            font.masks.extend_from_slice(&mask);
        }
        if index.overrun() {
            return None;
        }
        font.glyphs[b' ' as usize].advance = font.glyphs[if quill { b'I' } else { b'i' } as usize].advance;
        Some(font)
    }

    /// Width in pixels, counting colour tags as text.
    pub fn width(&self, text: &str) -> i32 {
        latin1(text).map(|c| self.glyphs[c as usize].advance).sum()
    }

    /// Width in pixels without colour tags.
    pub fn tagged_width(&self, text: &str) -> i32 {
        pieces(text).map(|p| if let Piece::Char(c) = p { self.glyphs[c as usize].advance } else { 0 }).sum()
    }

    fn plot(&self, canvas: &mut Canvas, c: u8, x: i32, y: i32, mut ink: impl FnMut(&mut u32)) {
        let g = self.glyphs[c as usize];
        if c == b' ' {
            return;
        }
        let mask = &self.masks[g.at..g.at + g.width * g.height];
        canvas.blit(mask, x + g.x, y + g.y, g.width as i32, g.height as i32, 1, |dst, src| {
            for (d, &s) in dst.iter_mut().zip(src) {
                if s != 0 {
                    ink(d);
                }
            }
        });
    }

    /// Draws text with its baseline at `y`.
    pub fn draw(&self, canvas: &mut Canvas, text: &str, mut x: i32, y: i32, rgb: u32) {
        for c in latin1(text) {
            self.plot(canvas, c, x, y - self.height, |d| *d = rgb);
            x += self.glyphs[c as usize].advance;
        }
    }

    pub fn draw_centred(&self, canvas: &mut Canvas, text: &str, x: i32, y: i32, rgb: u32) {
        self.draw(canvas, text, x - self.width(text) / 2, y, rgb);
    }

    pub fn draw_right(&self, canvas: &mut Canvas, text: &str, x: i32, y: i32, rgb: u32, shadow: bool) {
        let x = x - self.width(text);
        if shadow {
            self.draw(canvas, text, x + 1, y + 1, 0);
        }
        self.draw(canvas, text, x, y, rgb);
    }

    /// Draws text whose `@red@`-style tags change the colour, and `@str@` strikes the line through.
    pub fn draw_tagged(&self, canvas: &mut Canvas, text: &str, x: i32, y: i32, mut rgb: u32, shadow: bool) {
        let (start, y) = (x, y - self.height);
        let (mut x, mut strike) = (x, false);
        for piece in pieces(text) {
            match piece {
                Piece::Tag(['s', 't', 'r']) => strike = true,
                Piece::Tag(['e', 'n', 'd']) => strike = false,
                Piece::Tag(tag) => rgb = tag_colour(tag).unwrap_or(rgb),
                Piece::Char(c) => {
                    if shadow {
                        self.plot(canvas, c, x + 1, y + 1, |d| *d = 0);
                    }
                    self.plot(canvas, c, x, y, |d| *d = rgb);
                    x += self.glyphs[c as usize].advance;
                }
            }
        }
        if strike {
            canvas.hline(start, y + (self.height as f64 * 0.7) as i32, x - start, DARK_RED);
        }
    }

    pub fn draw_tagged_centred(&self, canvas: &mut Canvas, text: &str, x: i32, y: i32, rgb: u32, shadow: bool) {
        self.draw_tagged(canvas, text, x - self.tagged_width(text) / 2, y, rgb, shadow);
    }

    /// Slightly transparent text with uneven spacing, seeded so that it stays still between frames.
    pub fn draw_jittered(&self, canvas: &mut Canvas, text: &str, mut x: i32, y: i32, mut rgb: u32, shadow: bool, seed: i64) {
        let mut random = JavaRandom::new(seed);
        let alpha = (random.next() & 0x1f) as u32 + 192;
        let y = y - self.height;
        for piece in pieces(text) {
            match piece {
                Piece::Tag(tag) => rgb = tag_colour(tag).unwrap_or(rgb),
                Piece::Char(c) => {
                    if shadow {
                        self.plot(canvas, c, x + 1, y + 1, |d| *d = blend_split(0, *d, 192));
                    }
                    self.plot(canvas, c, x, y, |d| *d = blend_split(rgb, *d, alpha));
                    x += self.glyphs[c as usize].advance + (random.next() & 3 == 0) as i32;
                }
            }
        }
    }

    /// Centred text whose letters swing; `phase` advances the motion.
    pub fn draw_wave(&self, canvas: &mut Canvas, text: &str, x: i32, y: i32, rgb: u32, phase: i32, wave: Wave) {
        let mut x = x - self.width(text) / 2;
        let y = y - self.height;
        let phase = phase as f64;
        for (i, c) in latin1(text).enumerate() {
            let i = i as f64;
            let swing = |rate: f64| ((i / rate + phase / 5.0).sin() * 5.0) as i32;
            let (dx, dy) = match wave {
                Wave::Vertical => (0, swing(2.0)),
                Wave::Both => (swing(5.0), swing(3.0)),
                Wave::Shake { age } => (0, ((i / 1.5 + phase).sin() * (7.0 - age as f64 / 8.0).max(0.0)) as i32),
            };
            self.plot(canvas, c, x + dx, y + dy, |d| *d = rgb);
            x += self.glyphs[c as usize].advance;
        }
    }
}

fn latin1(text: &str) -> impl Iterator<Item = u8> {
    text.chars().filter_map(|c| u8::try_from(c as u32).ok())
}

/// Like [`blend`], but rounds the two halves separately, as glyph blending does.
fn blend_split(src: u32, dst: u32, alpha: u32) -> u32 {
    blend(src, 0, alpha) + blend(0, dst, alpha)
}
