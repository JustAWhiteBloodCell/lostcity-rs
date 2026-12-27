//! Turns music and effects into one stream of samples.

use crate::effects::RATE;
use rustysynth::{MidiFile, MidiFileSequencer, SoundFont, Synthesizer, SynthesizerSettings};
use std::{
    io::Cursor,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
};

/// Music fades by a quarter of a decibel every so many samples, until it is this much quieter.
const FADE_STEP: f32 = 0.25;
const FADE_EVERY: usize = RATE as usize / 20;
const FADED: f32 = 36.0;
/// More effects than this at once would only be noise.
const MOST_WAVES: usize = 32;
/// Makes the music as loud as that of the original, on average over a few songs.
const MUSIC_GAIN: f32 = 0.85;

/// Music that is ready to be played.
pub type Tune = Arc<MidiFile>;

/// Reads music in the MIDI format.
pub fn load_tune(data: &[u8]) -> Option<Tune> {
    MidiFile::new(&mut Cursor::new(data)).ok().map(Arc::new)
}

/// Reads instruments in the SoundFont 2 format.
pub fn load_instruments(data: &[u8]) -> Result<Arc<SoundFont>, String> {
    SoundFont::new(&mut Cursor::new(data)).map(Arc::new).map_err(|e| e.to_string())
}

/// What the mixer can be told. Volumes are in decibels, 0 being the loudest.
pub enum Order {
    /// The instruments. There is no music without them.
    Instruments(Arc<SoundFont>),
    Music { tune: Tune, fade: bool },
    Silence,
    MusicVolume(f32),
    /// Made by [`crate::Effects::play`].
    Wave(Vec<u8>),
    WaveVolume(f32),
}

pub type Orders = Sender<Order>;

pub struct Mixer {
    orders: Receiver<Order>,
    synth: Option<MidiFileSequencer>,
    /// What plays now, for when the instruments arrive late.
    tune: Option<Tune>,
    /// What plays once the music has faded away.
    next: Option<Tune>,
    volume: f32,
    /// How much quieter the music is than it should be.
    faded: f32,
    /// Samples until the next step of fading.
    fade_in: usize,
    waves: Vec<(Vec<u8>, usize)>,
    wave_volume: f32,
    sides: [Vec<f32>; 2],
}

fn gain(decibels: f32) -> f32 {
    10f32.powf(decibels / 20.0)
}

impl Mixer {
    pub fn new() -> (Self, Orders) {
        let (sender, orders) = channel();
        let mixer = Mixer {
            orders,
            synth: None,
            tune: None,
            next: None,
            volume: 0.0,
            faded: 0.0,
            fade_in: FADE_EVERY,
            waves: Vec::new(),
            wave_volume: 0.0,
            sides: Default::default(),
        };
        (mixer, sender)
    }

    fn start(&mut self, tune: Option<Tune>) {
        (self.faded, self.next) = (0.0, None);
        if let Some(synth) = &mut self.synth {
            match &tune {
                Some(tune) => synth.play(tune, false),
                None => synth.stop(),
            }
        }
        self.tune = tune;
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::Instruments(font) => {
                let mut settings = SynthesizerSettings::new(RATE as i32);
                settings.enable_reverb_and_chorus = false;
                self.synth = Synthesizer::new(&font, &settings).ok().map(|mut synth| {
                    synth.set_master_volume(MUSIC_GAIN);
                    MidiFileSequencer::new(synth)
                });
                let tune = self.tune.take();
                self.start(tune);
            }
            Order::Music { tune, fade: true } if self.tune.is_some() => self.next = Some(tune),
            Order::Music { tune, .. } => self.start(Some(tune)),
            Order::Silence => self.start(None),
            Order::MusicVolume(volume) => self.volume = volume,
            Order::Wave(wave) if self.waves.len() < MOST_WAVES => self.waves.push((wave, 0)),
            Order::Wave(_) => {}
            Order::WaveVolume(volume) => self.wave_volume = volume,
        }
    }

    /// Makes the next samples, [`RATE`] times a second, left and right in turns.
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        while let Ok(order) = self.orders.try_recv() {
            self.obey(order);
        }
        let mut done = 0;
        while done < out.len() {
            let count = if self.next.is_some() { self.fade_in } else { FADE_EVERY }.min(out.len() - done);
            self.music(&mut out[done..done + count]);
            done += count;
            if self.next.is_none() {
                continue;
            }
            self.fade_in -= count;
            if self.fade_in == 0 {
                (self.faded, self.fade_in) = (self.faded + FADE_STEP, FADE_EVERY);
                if self.faded - self.volume >= FADED {
                    let next = self.next.take();
                    self.start(next);
                }
            }
        }

        let loud = gain(self.wave_volume) / 128.0;
        self.waves.retain_mut(|(wave, at)| {
            for (out, &sample) in out.iter_mut().zip(&wave[*at..]) {
                let sample = (sample as f32 - 128.0) * loud;
                *out = out.map(|s| s + sample);
            }
            *at = (*at + out.len()).min(wave.len());
            *at < wave.len()
        });
        out.iter_mut().flatten().for_each(|s| *s = s.clamp(-1.0, 1.0));
    }

    fn music(&mut self, out: &mut [[f32; 2]]) {
        let (Some(synth), true) = (&mut self.synth, self.tune.is_some()) else { return out.fill([0.0; 2]) };
        let loud = gain(self.volume - self.faded);
        self.sides.iter_mut().for_each(|side| side.resize(out.len(), 0.0));
        let [left, right] = &mut self.sides;
        synth.render(left, right);
        for (out, (l, r)) in out.iter_mut().zip(left.iter().zip(right)) {
            *out = [l * loud, *r * loud];
        }
    }
}
