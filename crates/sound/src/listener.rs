//! Decides what can be heard, from what happens in the game.

use crate::{
    effects::{Effects, RATE},
    mixer::{Order, Orders},
};
use lc_client::{CYCLE_MS, Event};
use std::time::{Duration, Instant};

/// The most effects that wait for their turn.
const MOST_WAITING: usize = 50;

/// How loud something is, by the setting in the game: 0 is the loudest, 3 is quiet and 4 is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume(pub i32);

impl Volume {
    fn decibels(self) -> Option<f32> {
        (self.0 != 4).then_some(self.0.clamp(0, 3) as f32 * -4.0)
    }
}

/// What one character hears. It keeps up with the music while another character is shown.
#[derive(Default)]
pub struct Ear {
    song: Option<u16>,
    /// Milliseconds until a jingle is over and the song goes on.
    jingle: i32,
    /// Sound, repetitions and cycles left to wait.
    waiting: Vec<(u16, u8, i32)>,
    /// Music to begin, and whether what plays now fades out before.
    begin: Option<(u16, bool)>,
}

impl Ear {
    pub fn hear(&mut self, event: &Event) {
        match *event {
            Event::Song(song) => {
                if self.song != song && self.jingle == 0 {
                    self.begin = song.map(|s| (s, true)).or(self.begin);
                }
                self.song = song;
            }
            Event::Jingle { id, delay } => (self.begin, self.jingle) = (Some((id, false)), delay.into()),
            Event::Sound { id, loops, delay } if self.waiting.len() < MOST_WAITING => self.waiting.push((id, loops, delay.into())),
            _ => {}
        }
    }

    /// Forgets everything but the song, for when nobody listens.
    pub fn ignore(&mut self) {
        self.waiting.clear();
        (self.begin, self.jingle) = (None, 0);
    }

    /// The music of the place where the character is.
    pub fn song(&self) -> Option<u16> {
        self.song
    }
}

/// Plays what the ear of the moment hears.
pub struct Speaker {
    effects: Effects,
    orders: Orders,
    music: Volume,
    waves: Volume,
    /// The latest effect, and when it ends.
    last: Option<(u16, u8)>,
    ends: Instant,
}

impl Speaker {
    pub fn new(effects: Effects, orders: Orders) -> Self {
        Speaker { effects, orders, music: Volume(0), waves: Volume(0), last: None, ends: Instant::now() }
    }

    fn order(&self, order: Order) {
        // Fails when the sound card is gone, and then there is nothing to do about it.
        let _ = self.orders.send(order);
    }

    pub fn has_music(&self) -> bool {
        self.music.decibels().is_some()
    }

    /// Takes over the settings of the character. Tells if that switches the music on or off.
    pub fn set(&mut self, music: Volume, waves: Volume) -> Option<bool> {
        let had_music = self.has_music();
        if music != self.music {
            self.music = music;
            if let Some(volume) = music.decibels() {
                self.order(Order::MusicVolume(volume));
            }
        }
        if waves != self.waves {
            self.waves = waves;
            if let Some(volume) = waves.decibels() {
                self.order(Order::WaveVolume(volume));
            }
        }
        (had_music != self.has_music()).then_some(self.has_music())
    }

    /// Lets so many cycles pass. Returns the music to begin, and whether what plays fades out before.
    pub fn listen(&mut self, ear: &mut Ear, cycles: i32) -> Option<(u16, bool)> {
        if self.waves.decibels().is_none() {
            ear.waiting.clear();
        }
        let mut now = Vec::new();
        ear.waiting.retain_mut(|(id, loops, delay)| {
            // The silence at the start of an effect was cut off.
            let due = *delay + self.effects.delay(*id) <= 0;
            *delay -= cycles;
            if due {
                now.push((*id, *loops));
            }
            !due
        });
        for effect in now {
            self.play(effect);
        }
        if ear.jingle > 0 {
            ear.jingle = (ear.jingle - cycles * CYCLE_MS as i32).max(0);
            if ear.jingle == 0 && ear.begin.is_none() {
                ear.begin = ear.song.map(|song| (song, true));
            }
        }
        ear.begin.take().filter(|_| self.has_music())
    }

    /// An effect is left out if one that already plays lasts longer, unless it is the same again.
    fn play(&mut self, (id, loops): (u16, u8)) {
        let Some(wave) = self.effects.play(id, loops) else { return };
        let ends = Instant::now() + Duration::from_secs_f64(wave.len() as f64 / RATE as f64);
        let again = self.last == Some((id, loops));
        if !again && ends <= self.ends {
            return;
        }
        if !again {
            (self.last, self.ends) = (Some((id, loops)), ends);
        }
        self.order(Order::Wave(wave));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jingle_interrupts_the_song() {
        let (_, orders) = crate::Mixer::new();
        let mut speaker = Speaker::new(Effects::load(&[255, 255], || 0.5), orders);
        let mut ear = Ear::default();
        ear.hear(&Event::Song(Some(7)));
        assert_eq!(speaker.listen(&mut ear, 1), Some((7, true)));
        ear.hear(&Event::Song(Some(7)));
        assert_eq!(speaker.listen(&mut ear, 1), None);
        ear.hear(&Event::Jingle { id: 3, delay: 100 });
        assert_eq!(speaker.listen(&mut ear, 1), Some((3, false)));
        ear.hear(&Event::Song(Some(8)));
        assert_eq!(speaker.listen(&mut ear, 3), None);
        assert_eq!(speaker.listen(&mut ear, 1), Some((8, true)));

        assert_eq!(speaker.set(Volume(4), Volume(0)), Some(false));
        ear.hear(&Event::Song(Some(9)));
        assert_eq!(speaker.listen(&mut ear, 1), None);
        assert_eq!(speaker.set(Volume(1), Volume(0)), Some(true));
        assert_eq!(speaker.set(Volume(2), Volume(4)), None);
        assert_eq!(ear.song(), Some(9));
    }
}
