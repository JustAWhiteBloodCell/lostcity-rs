//! A filter that changes over the course of a sound.

use crate::effects::Envelope;
use lc_io::Reader;

/// Pairs of numbers for one of the two halves of a filter, at the start and the end of the sound.
type Points = [[(i32, i32); 4]; 2];

#[derive(Default)]
pub struct Filter {
    pairs: [usize; 2],
    unities: [i32; 2],
    points: [Points; 2],
    /// How far it has come from start to end.
    range: Envelope,
}

/// The numbers of a filter at one moment, as 16.16.
#[derive(Default)]
struct Coefficients {
    gain: i32,
    forward: [i32; 8],
    back: [i32; 8],
}

fn scaled(a: i32, b: i32) -> i32 {
    ((a as i64 * b as i64) >> 16) as i32
}

fn between([from, to]: [i32; 2], t: f32) -> f32 {
    from as f32 + t * (to - from) as f32
}

impl Filter {
    pub fn load(r: &mut Reader) -> Option<Self> {
        let count = r.g1() as usize;
        if count == 0 {
            return None;
        }
        let mut f = Filter { pairs: [count >> 4, count & 15], unities: [r.g2(), r.g2()], ..Filter::default() };
        let moves = r.g1();
        let mut spare = (0, 0);
        for half in 0..2 {
            for pair in 0..f.pairs[half] {
                *f.points[half][0].get_mut(pair).unwrap_or(&mut spare) = (r.g2(), r.g2());
            }
        }
        for half in 0..2 {
            for pair in 0..f.pairs[half].min(4) {
                let stays = moves & 1 << (half * 4 + pair) == 0;
                f.points[half][1][pair] = if stays { f.points[half][0][pair] } else { (r.g2(), r.g2()) };
            }
        }
        if moves != 0 || f.unities[0] != f.unities[1] {
            f.range.load_points(r);
        }
        f.pairs = f.pairs.map(|n| n.min(4));
        Some(f)
    }

    /// Distance from the centre and angle of a pair.
    fn pole(&self, half: usize, pair: usize, t: f32) -> (f32, f32) {
        let [from, to] = self.points[half].map(|p| p[pair]);
        let hertz = 2f64.powf((between([from.0, to.0], t) * 1.2207031e-4) as f64) as f32 * 32.703197;
        let level = between([from.1, to.1], t) * 0.0015258789;
        (1.0 - 10f64.powf((-level / 20.0) as f64) as f32, hertz * std::f32::consts::PI / 11025.0)
    }

    fn coefficients(&self, at: i32) -> Coefficients {
        let t = at as f32 / 65536.0;
        let gain = 0.1f64.powf((between(self.unities, t) * 0.0030517578 / 20.0) as f64) as f32;
        let [forward, back] = [0, 1].map(|half| {
            let mut c = [0f32; 8];
            for pair in 0..self.pairs[half] {
                let (radius, angle) = self.pole(half, pair, t);
                let (a, b) = (-2.0 * radius * (angle as f64).cos() as f32, radius * radius);
                if pair == 0 {
                    (c[0], c[1]) = (a, b);
                    continue;
                }
                let last = pair * 2 - 1;
                c[last + 2] = c[last] * b;
                c[last + 1] = c[last] * a + c[last - 1] * b;
                for i in (2..=last).rev() {
                    c[i] += c[i - 1] * a + c[i - 2] * b;
                }
                c[1] += c[0] * a + b;
                c[0] += a;
            }
            c.map(|c| ((if half == 0 { c * gain } else { c }) * 65536.0) as i32)
        });
        Coefficients { gain: (gain * 65536.0) as i32, forward, back }
    }

    pub fn apply(&mut self, samples: &mut [i32]) {
        let [ahead, behind] = self.pairs.map(|n| n * 2);
        let count = samples.len();
        if ahead + behind == 0 || count < ahead + behind {
            return;
        }
        self.range.reset();
        let length = count as i32 + 1;
        let mut at = self.range.next(length);
        let mut c = self.coefficients(at);
        for i in 0..count {
            if i > 0 && i % 128 == 0 && i < count - ahead {
                c = self.coefficients(at);
            }
            let mut value = 0i32;
            if i < count - ahead {
                value = scaled(samples[i + ahead], c.gain);
            }
            // What lies beyond the end of the sound counts as silence.
            for j in (i + ahead).saturating_sub(count)..ahead {
                value = value.wrapping_add(scaled(samples[i + ahead - j - 1], c.forward[j]));
            }
            for j in 0..behind.min(i) {
                value = value.wrapping_sub(scaled(samples[i - j - 1], c.back[j]));
            }
            samples[i] = value;
            at = self.range.next(length);
        }
    }
}
