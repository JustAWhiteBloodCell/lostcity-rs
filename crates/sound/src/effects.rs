//! Sound effects. They are not recordings but recipes for up to ten tones.

use crate::filter::Filter;
use lc_io::Reader;

/// Samples per second.
pub const RATE: u32 = 22050;
/// No sound is longer than twenty seconds.
const LONGEST: usize = RATE as usize * 20 - 44;
const TABLE: usize = 1 << 15;

/// As JavaScript turns numbers into integers.
fn int(v: f64) -> i32 {
    v as i64 as i32
}

/// A value that changes over time, along straight lines.
#[derive(Default, Clone)]
pub struct Envelope {
    form: i32,
    start: i32,
    end: i32,
    /// When each point is reached, out of 65536, and its height.
    points: Vec<(i32, i32)>,

    threshold: i32,
    position: usize,
    delta: i32,
    amplitude: i32,
    ticks: i32,
}

impl Envelope {
    fn load(r: &mut Reader) -> Self {
        let mut e = Envelope { form: r.g1(), start: r.g4(), end: r.g4(), ..Envelope::default() };
        e.load_points(r);
        e
    }

    pub fn load_points(&mut self, r: &mut Reader) {
        self.points = (0..r.g1()).map(|_| (r.g2(), r.g2())).collect();
    }

    /// Two in a row, or nothing if the next byte is 0.
    fn load_pair(r: &mut Reader) -> Option<[Self; 2]> {
        if r.g1() == 0 {
            return None;
        }
        r.pos -= 1;
        Some([Envelope::load(r), Envelope::load(r)])
    }

    pub fn reset(&mut self) {
        (self.threshold, self.position, self.delta, self.amplitude, self.ticks) = (0, 0, 0, 0, 0);
    }

    /// The next value of so many.
    pub fn next(&mut self, length: i32) -> i32 {
        if self.ticks >= self.threshold {
            let point = |i: usize| self.points.get(i).copied().unwrap_or((0, 0));
            self.amplitude = point(self.position).1 << 15;
            self.position = (self.position + 1).min(self.points.len().saturating_sub(1));
            let (time, height) = point(self.position);
            self.threshold = int(time as f64 / 65536.0 * length as f64);
            if self.threshold > self.ticks {
                self.delta = (((height << 15) as i64 - self.amplitude as i64) / (self.threshold - self.ticks) as i64) as i32;
            }
        }
        let value = self.amplitude;
        self.amplitude = value.wrapping_add(self.delta);
        self.ticks += 1;
        value >> 15
    }
}

#[derive(Default, Clone, Copy)]
struct Harmonic {
    volume: i32,
    semitone: i32,
    delay: i32,
}

struct Tone {
    frequency: Envelope,
    amplitude: Envelope,
    /// How fast and how far the frequency and the amplitude waver.
    vibrato: Option<[Envelope; 2]>,
    tremolo: Option<[Envelope; 2]>,
    /// Silence and sound take turns: how long each lasts.
    gate: Option<[Envelope; 2]>,
    harmonics: [Harmonic; 5],
    echo_delay: i32,
    echo_volume: i32,
    /// In milliseconds.
    length: i32,
    start: i32,
    filter: Option<Filter>,
}

/// Shapes of waves that would take long to work out.
struct Waves {
    noise: Vec<i8>,
    sine: Vec<i32>,
}

impl Waves {
    fn at(&self, amplitude: i32, phase: i32, form: i32) -> i32 {
        let place = phase & 0x7fff;
        match form {
            1 if place < 16384 => amplitude,
            1 => amplitude.wrapping_neg(),
            2 => self.sine[place as usize].wrapping_mul(amplitude) >> 14,
            3 => (place.wrapping_mul(amplitude) >> 14).wrapping_sub(amplitude),
            4 => (self.noise[((phase / 2607) & 0x7fff) as usize] as i32).wrapping_mul(amplitude),
            _ => 0,
        }
    }
}

/// What makes something waver: the envelopes and the pace of a wave.
struct Waver<'a> {
    envelopes: &'a mut [Envelope; 2],
    pace: i32,
    base: i32,
    phase: i32,
}

impl<'a> Waver<'a> {
    fn new(envelopes: &'a mut Option<[Envelope; 2]>, step: f64) -> Option<Self> {
        let envelopes = envelopes.as_mut()?;
        envelopes.iter_mut().for_each(Envelope::reset);
        let rate = &envelopes[0];
        let pace = int((rate.end as f64 - rate.start as f64) * 32.768 / step);
        let base = int(rate.start as f64 * 32.768 / step);
        Some(Waver { envelopes, pace, base, phase: 0 })
    }

    fn next(&mut self, waves: &Waves, count: i32) -> i32 {
        let [rate, range] = &mut *self.envelopes;
        let (faster, range) = (rate.next(count), range.next(count));
        let value = waves.at(range, self.phase, rate.form) >> 1;
        self.phase = self.phase.wrapping_add(faster.wrapping_mul(self.pace) >> 16).wrapping_add(self.base);
        value
    }
}

fn samples(milliseconds: i32) -> i32 {
    (milliseconds as i64 * RATE as i64 / 1000) as i32
}

impl Tone {
    fn load(r: &mut Reader) -> Self {
        let mut tone = Tone {
            frequency: Envelope::load(r),
            amplitude: Envelope::load(r),
            vibrato: Envelope::load_pair(r),
            tremolo: Envelope::load_pair(r),
            gate: Envelope::load_pair(r),
            harmonics: Default::default(),
            echo_delay: 0,
            echo_volume: 0,
            length: 0,
            start: 0,
            filter: None,
        };
        for i in 0..10 {
            let volume = r.gsmarts();
            if volume == 0 {
                break;
            }
            let harmonic = Harmonic { volume, semitone: r.gsmart(), delay: r.gsmarts() };
            if let Some(place) = tone.harmonics.get_mut(i) {
                *place = harmonic;
            }
        }
        (tone.echo_delay, tone.echo_volume) = (r.gsmarts(), r.gsmarts());
        (tone.length, tone.start) = (r.g2(), r.g2());
        tone.filter = Filter::load(r);
        tone
    }

    /// Makes 16-bit samples.
    fn play(&mut self, waves: &Waves) -> Vec<i32> {
        let count = samples(self.length);
        let mut out = vec![0i32; count as usize];
        if self.length < 10 {
            return out;
        }
        let step = count as f64 / self.length as f64;
        self.frequency.reset();
        self.amplitude.reset();
        let mut vibrato = Waver::new(&mut self.vibrato, step);
        let mut tremolo = Waver::new(&mut self.tremolo, step);

        let base = &self.frequency;
        let span = (base.end as f64 - base.start as f64) * 32.768;
        let (form, offset) = (base.form, int(base.start as f64 * 32.768 / step));
        // Phase, delay, volume and pace.
        let mut voices: Vec<_> = self.harmonics.iter().filter(|h| h.volume != 0)
            .map(|h| (0i32, int(h.delay as f64 * step), (h.volume << 14) / 100, int(span * 1.0057929410678534f64.powi(h.semitone) / step)))
            .collect();
        for i in 0..count {
            let mut frequency = self.frequency.next(count);
            let mut amplitude = self.amplitude.next(count);
            if let Some(v) = &mut vibrato {
                frequency = frequency.wrapping_add(v.next(waves, count));
            }
            if let Some(t) = &mut tremolo {
                amplitude = amplitude.wrapping_mul(t.next(waves, count).wrapping_add(32768)) >> 15;
            }
            for (phase, delay, volume, pace) in &mut voices {
                if let Some(sample) = out.get_mut((i + *delay) as usize) {
                    *sample = sample.wrapping_add(waves.at(amplitude.wrapping_mul(*volume) >> 15, *phase, form));
                    *phase = phase.wrapping_add(frequency.wrapping_mul(*pace) >> 16).wrapping_add(offset);
                }
            }
        }

        if let Some(gate) = &mut self.gate {
            gate.iter_mut().for_each(Envelope::reset);
            let (start, span) = (gate[0].start as i64, gate[0].end as i64 - gate[0].start as i64);
            let (mut counter, mut muted) = (0, true);
            for sample in &mut out {
                let [off, on] = gate.each_mut().map(|g| g.next(count));
                let threshold = start + ((span * if muted { off } else { on } as i64) as i32 >> 8) as i64;
                counter += 256;
                if counter >= threshold {
                    counter = 0;
                    muted = !muted;
                }
                if muted {
                    *sample = 0;
                }
            }
        }
        if self.echo_delay > 0 && self.echo_volume > 0 {
            let delay = int(self.echo_delay as f64 * step) as usize;
            for i in delay..out.len() {
                out[i] = out[i].wrapping_add(out[i - delay].wrapping_mul(self.echo_volume) / 100);
            }
        }
        if let Some(filter) = &mut self.filter {
            filter.apply(&mut out);
        }
        out.iter_mut().for_each(|s| *s = (*s).clamp(-32768, 32767));
        out
    }
}

struct Effect {
    tones: Vec<Tone>,
    /// The part that repeats, in milliseconds.
    repeated: (i32, i32),
    /// Cycles of silence that were cut off the start.
    delay: i32,
}

impl Effect {
    fn load(r: &mut Reader) -> Self {
        let mut tones = Vec::new();
        for _ in 0..10 {
            if r.g1() != 0 {
                r.pos -= 1;
                tones.push(Tone::load(r));
            }
        }
        let (begin, end) = (r.g2(), r.g2());
        let starts = tones.iter().map(|t| t.start / 20).chain((begin < end).then_some(begin / 20));
        let delay = starts.min().unwrap_or(0);
        tones.iter_mut().for_each(|t| t.start -= delay * 20);
        let cut = if begin < end { delay * 20 } else { 0 };
        Effect { tones, repeated: (begin - cut, end - cut), delay }
    }

    fn play(&mut self, waves: &Waves, loops: u8) -> Vec<u8> {
        let duration = self.tones.iter().map(|t| t.length + t.start).max().unwrap_or(0);
        let count = samples(duration);
        let (from, to) = (samples(self.repeated.0), samples(self.repeated.1));
        let fits = (0..=count).contains(&from) && (0..=count).contains(&to) && from < to;
        let loops = if fits { loops as i32 } else { 0 };
        let total = (count + (to - from) * (loops - 1)).max(0) as usize;

        // The middle of 8 bits without a sign.
        let mut out = vec![128u8; count.max(0) as usize];
        for tone in &mut self.tones {
            let start = samples(tone.start) as usize;
            for (out, sample) in out.iter_mut().skip(start).zip(tone.play(waves)) {
                *out = out.wrapping_add((sample >> 8) as u8);
            }
        }
        if loops > 1 {
            let (from, to) = (from as usize, to as usize);
            let rest = out.split_off(to);
            for _ in 1..loops {
                if out.len() > LONGEST {
                    break;
                }
                out.extend_from_within(from..to);
            }
            out.extend(rest);
        }
        out.resize(total, 128);
        out.truncate(LONGEST);
        out
    }
}

/// Every sound effect of the game.
pub struct Effects {
    waves: Waves,
    all: Vec<Option<Effect>>,
}

impl Effects {
    /// From `sounds.dat` of the archive `sounds`. `random` gives numbers from 0 up to 1.
    pub fn load(data: &[u8], mut random: impl FnMut() -> f64) -> Self {
        let waves = Waves {
            noise: (0..TABLE).map(|_| if random() > 0.5 { 1 } else { -1 }).collect(),
            sine: (0..TABLE).map(|i| ((i as f64 / 5215.1903).sin() * 16384.0) as i32).collect(),
        };
        let (mut r, mut all) = (Reader::new(data), Vec::new());
        loop {
            let id = r.g2() as usize;
            if id == 65535 || r.overrun() {
                break;
            }
            if all.len() <= id {
                all.resize_with(id + 1, || None);
            }
            all[id] = Some(Effect::load(&mut r));
        }
        Effects { waves, all }
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Cycles to wait before playing a sound.
    pub fn delay(&self, id: u16) -> i32 {
        self.all.get(id as usize).and_then(Option::as_ref).map_or(0, |e| e.delay)
    }

    /// Makes a sound: 8 bits without a sign, [`RATE`] times a second.
    pub fn play(&mut self, id: u16, loops: u8) -> Option<Vec<u8>> {
        Some(self.all.get_mut(id as usize)?.as_mut()?.play(&self.waves, loops))
    }
}
