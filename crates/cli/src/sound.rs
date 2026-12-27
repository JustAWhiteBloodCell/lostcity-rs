//! Plays what the character on the screen hears.

use crate::{Result, art};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use lc_cache::{Archive, Assets, unpack_file};
use lc_client::Session;
use lc_net::{Files, OnDemand, World, load_public};
use lc_sound::{Ear, Effects, Mixer, Order, Orders, RATE, Speaker, Volume, load_instruments, load_tune};
use lc_view::{noise, setting};
use std::{
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

/// Where the server keeps the instruments that the original client in the browser plays with.
const INSTRUMENTS: &str = "/client/SCC1_Florestan.sf2";
/// Music of the title screen.
const TITLE_SONG: u16 = 0;
/// Client settings for how loud things are.
const MUSIC: i32 = 3;
const WAVES: i32 = 4;

/// Music to play and whether what plays now fades out before, or silence.
type Wish = Option<(u16, bool)>;

/// Brings the mixer's samples to the rate of the sound card.
struct Resampler {
    mixer: Mixer,
    buffer: [[f32; 2]; 256],
    used: usize,
    /// The samples around the current moment, which is between the middle two.
    near: [[f32; 2]; 4],
    at: f32,
    step: f32,
}

impl Resampler {
    fn new(mixer: Mixer, rate: u32) -> Self {
        Resampler { mixer, buffer: [[0.0; 2]; 256], used: 256, near: [[0.0; 2]; 4], at: 0.0, step: RATE as f32 / rate as f32 }
    }

    fn next(&mut self) -> [f32; 2] {
        self.at += self.step;
        while self.at >= 1.0 {
            self.at -= 1.0;
            if self.used == self.buffer.len() {
                self.mixer.render(&mut self.buffer);
                self.used = 0;
            }
            self.near.rotate_left(1);
            self.near[3] = self.buffer[self.used];
            self.used += 1;
        }
        // A curve through the middle two, in the direction that their neighbours give.
        let ([a, b, c, d], t) = (self.near, self.at);
        std::array::from_fn(|i| {
            let (a, b, c, d) = (a[i], b[i], c[i], d[i]);
            let bend = [(c - a) / 2.0, a - 2.5 * b + 2.0 * c - d / 2.0, (d - a) / 2.0 + 1.5 * (b - c)];
            (((bend[2] * t + bend[1]) * t + bend[0]) * t + b).clamp(-1.0, 1.0)
        })
    }
}

fn start<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: StreamConfig, mixer: Mixer) -> Result<Stream> {
    let (channels, mut from) = (config.channels.max(1) as usize, Resampler::new(mixer, config.sample_rate));
    let fill = move |data: &mut [T], _: &_| {
        for frame in data.chunks_mut(channels) {
            let [left, right] = from.next();
            let samples = if channels == 1 { [(left + right) / 2.0, 0.0] } else { [left, right] };
            for (i, to) in frame.iter_mut().enumerate() {
                *to = T::from_sample(samples.get(i).copied().unwrap_or(0.0));
            }
        }
    };
    let stream = device.build_output_stream(config, fill, |e| eprintln!("sound: {e}"), None)?;
    stream.play()?;
    Ok(stream)
}

fn open(mixer: Mixer) -> Result<Stream> {
    let device = cpal::default_host().default_output_device().ok_or("there is no sound card")?;
    let config = device.default_output_config()?;
    let format = config.sample_format();
    let config = config.into();
    match format {
        SampleFormat::F32 => start::<f32>(&device, config, mixer),
        SampleFormat::I32 => start::<i32>(&device, config, mixer),
        SampleFormat::I16 => start::<i16>(&device, config, mixer),
        SampleFormat::U8 => start::<u8>(&device, config, mixer),
        other => Err(format!("the sound card wants samples as {other}").into()),
    }
}

/// Fetches the instruments and then the music that is asked for, until nobody can ask any more.
fn load_music(world: &World, files: &Files, assets: &Assets, orders: &Orders, wishes: &Receiver<Wish>) -> Result {
    orders.send(Order::Instruments(load_instruments(&load_public(world, files, INSTRUMENTS)?)?))?;
    let mut service = OnDemand::new(world.clone(), files.clone());
    while let Ok(first) = wishes.recv() {
        // Only the latest wish counts.
        let Some((song, fade)) = wishes.try_iter().last().unwrap_or(first) else {
            orders.send(Order::Silence)?;
            continue;
        };
        let mut tune = None;
        if let Err(e) = service.fetch(&assets.index, &[(Archive::Midi, song)], |_, _, data| tune = data.and_then(|d| load_tune(&unpack_file(&d)?))) {
            eprintln!("music: {e}");
        }
        if let Some(tune) = tune {
            orders.send(Order::Music { tune, fade })?;
        }
    }
    Ok(())
}

pub struct Sound {
    speaker: Speaker,
    wishes: Sender<Wish>,
    /// The latest music that was asked for.
    song: Option<u16>,
    /// Ends the sound when dropped.
    _stream: Stream,
}

impl Sound {
    pub fn new(world: &World, files: &Files, assets: &Arc<Assets>) -> Result<Self> {
        let data = art::archive(world, files, &assets.checksums, "sounds")?.read("sounds.dat")?;
        let (mixer, orders) = Mixer::new();
        let stream = open(mixer)?;
        let (wishes, asked) = channel();
        let (world, files, assets, to) = (world.clone(), files.clone(), assets.clone(), orders.clone());
        thread::Builder::new().name("music loader".into()).spawn(move || {
            if let Err(e) = load_music(&world, &files, &assets, &to, &asked) {
                eprintln!("no music: {e}");
            }
        })?;
        Ok(Sound { speaker: Speaker::new(Effects::load(&data, noise()), orders), wishes, song: None, _stream: stream })
    }

    fn wish(&mut self, wish: Wish) {
        self.song = wish.map(|(song, _)| song);
        // Without instruments there is nobody to ask.
        let _ = self.wishes.send(wish);
    }

    /// Goes over to the music of another character, or of the title screen.
    pub fn change(&mut self, session: Option<&Session>, ear: &Ear) {
        let song = if session.is_some() { ear.song() } else { Some(TITLE_SONG) };
        if song.is_some() && song != self.song && self.speaker.has_music() {
            self.wish(song.map(|s| (s, true)));
        }
    }

    /// Lets so many cycles pass.
    pub fn turn(&mut self, session: Option<&Session>, ear: &mut Ear, cycles: i32) {
        if let Some(session) = session {
            let volume = |code| Volume(setting(session.game(), session.assets(), code));
            match self.speaker.set(volume(MUSIC), volume(WAVES)) {
                Some(true) => self.change(Some(session), ear),
                Some(false) => self.wish(None),
                None => {}
            }
        }
        if let Some(wish) = self.speaker.listen(ear, cycles) {
            self.wish(Some(wish));
        }
    }
}
