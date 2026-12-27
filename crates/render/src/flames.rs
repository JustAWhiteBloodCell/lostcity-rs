//! The fires on both sides of the title screen, now and then with a rune in them.

use crate::canvas::{Canvas, blend};
use crate::sprite::IndexedSprite;

const WIDTH: usize = 128;
const HEIGHT: usize = 256;
const SIZE: usize = WIDTH * HEIGHT;
/// Size of the part of the screen that each fire is in.
pub const FLAMES: (usize, usize) = (WIDTH, 265);

/// Heat or cooling by place.
type Field = Box<[u8]>;

pub struct Flames {
    runes: Vec<IndexedSprite>,
    /// Numbers from 0 up to 1.
    random: Box<dyn FnMut() -> f64 + Send>,
    fire: Field,
    spread: Field,
    /// What takes heat away; it moves up along with the fire, and its holes are the shape of a rune.
    cooling: Field,
    spare: Field,
    /// Rows that the cooling has moved up.
    risen: usize,
    /// How far each row sways to the side.
    sway: [i32; HEIGHT],
    /// Red, green and blue fire, by heat.
    colours: [[u32; 256]; 3],
    /// What is left of the time that the fire is green or blue.
    odd: [u32; 2],
}

/// From black to white, through a colour with only the first channel and one with the first two.
fn colours(channels: [u32; 3]) -> [u32; 256] {
    let mut heat = [0xffffff; 256];
    let mut under = 0;
    for (part, shift) in heat.as_chunks_mut::<64>().0.iter_mut().zip(channels) {
        for (i, c) in (0..).zip(part) {
            *c = under + ((i * 4) << shift);
        }
        under += 0xff << shift;
    }
    heat
}

/// Makes each place the average of the four around it.
fn blur(from: &[u8], to: &mut [u8]) {
    for y in 1..HEIGHT - 1 {
        let row = |y: usize| &from[y * WIDTH..][..WIDTH];
        let (above, here, below) = (row(y - 1), row(y), row(y + 1));
        let to = &mut to[y * WIDTH..][..WIDTH];
        for x in 1..WIDTH - 1 {
            to[x] = ((here[x - 1] as u16 + here[x + 1] as u16 + above[x] as u16 + below[x] as u16) / 4) as u8;
        }
    }
}

impl Flames {
    pub fn new(runes: Vec<IndexedSprite>, random: impl FnMut() -> f64 + Send + 'static) -> Self {
        let field = || vec![0; SIZE].into_boxed_slice();
        let mut flames = Flames {
            runes,
            random: Box::new(random),
            fire: field(),
            spread: field(),
            cooling: field(),
            spare: field(),
            risen: 0,
            sway: [0; HEIGHT],
            colours: [colours([16, 8, 0]), colours([8, 0, 16]), colours([0, 16, 8])],
            odd: [0; 2],
        };
        flames.cool(None);
        flames
    }

    /// A whole number below `limit`.
    fn pick(&mut self, limit: usize) -> usize {
        ((self.random)() * limit as f64) as usize
    }

    /// Makes new cooling, with the shape of a rune in it.
    fn cool(&mut self, rune: Option<usize>) {
        self.cooling.fill(0);
        for _ in 0..5000 {
            let place = self.pick(SIZE);
            self.cooling[place] = self.pick(256) as u8;
        }
        for _ in 0..20 {
            blur(&self.cooling, &mut self.spare);
            std::mem::swap(&mut self.cooling, &mut self.spare);
        }
        let Some(rune) = rune.and_then(|r| self.runes.get(r)) else { return };
        let f = rune.frame;
        for (y, row) in rune.pixels.chunks_exact(f.width.max(1)).enumerate() {
            for (x, _) in row.iter().enumerate().filter(|(_, p)| **p != 0) {
                let place = x + f.offset_x as usize + 16 + (y + f.offset_y as usize + 16) * WIDTH;
                if let Some(cooling) = self.cooling.get_mut(place) {
                    *cooling = 0;
                }
            }
        }
    }

    /// Lets the fire burn on. The original does so about every other cycle.
    pub fn burn(&mut self, cycle: i64) {
        self.rise(cycle);
        self.rise(cycle);
    }

    fn rise(&mut self, cycle: i64) {
        for x in 10..117 {
            if self.pick(100) < 50 {
                self.fire[x + (HEIGHT - 2) * WIDTH] = 255;
            }
        }
        for _ in 0..100 {
            let x = self.pick(124) + 2;
            let y = self.pick(128) + 128;
            self.fire[x + y * WIDTH] = 192;
        }
        blur(&self.fire, &mut self.spread);

        self.risen += 1;
        if self.risen > HEIGHT {
            self.risen -= HEIGHT;
            let rune = self.pick(12);
            self.cool(Some(rune));
        }
        for y in 1..HEIGHT - 1 {
            let below = &self.spread[(y + 1) * WIDTH..][..WIDTH];
            let cooling = &self.cooling[(y + self.risen) % HEIGHT * WIDTH..][..WIDTH];
            let to = &mut self.fire[y * WIDTH..][..WIDTH];
            for x in 1..WIDTH - 1 {
                to[x] = below[x].saturating_sub(cooling[x] / 5);
            }
        }

        self.sway.copy_within(1.., 0);
        let wave = |rate: f64, size: f64| (cycle as f64 / rate).sin() * size;
        self.sway[HEIGHT - 1] = (wave(14.0, 16.0) + wave(15.0, 14.0) + wave(16.0, 12.0)) as i32;

        self.odd = self.odd.map(|left| left.saturating_sub(4));
        if self.odd == [0, 0] {
            let which = self.pick(2000);
            if let Some(odd) = self.odd.get_mut(which) {
                *odd = 1024;
            }
        }
    }

    /// The colours of the moment, by heat.
    fn heat(&self) -> [u32; 256] {
        let [red, green, blue] = &self.colours;
        let (left, odd) = match self.odd {
            [0, 0] => return *red,
            [0, left] => (left, blue),
            [left, _] => (left, green),
        };
        std::array::from_fn(|i| match left {
            769.. => blend(odd[i], red[i], 1024 - left),
            257..=768 => odd[i],
            _ => blend(red[i], odd[i], 256 - left),
        })
    }

    /// Draws the left and right fire, each on a canvas of the size [`FLAMES`] that shows what is behind.
    pub fn draw(&self, [left, right]: [&mut Canvas; 2]) {
        let colours = self.heat();
        let burn = |canvas: &mut Canvas, from: usize, to: usize, width: usize| {
            let (Some(to), Some(from)) = (canvas.pixels.get_mut(to..to + width), self.fire.get(from..from + width)) else { return };
            for (to, &heat) in to.iter_mut().zip(from) {
                if heat != 0 {
                    *to = blend(colours[heat as usize], *to, heat as u32);
                }
            }
        };
        for (y, sway) in self.sway.iter().enumerate().take(HEIGHT - 1).skip(1) {
            let sway = sway * (HEIGHT - y) as i32 / HEIGHT as i32;
            let (from, to) = ((y - 1) * WIDTH, (y + 8) * WIDTH);
            let skipped = (sway + 22).max(0) as usize;
            burn(left, from + skipped, to, WIDTH - skipped);
            // A fire that sways far to the left goes on at the end of the row above, as in the original.
            burn(right, from, (to as i32 + 24 + sway) as usize, (103 - sway) as usize);
        }
    }
}
