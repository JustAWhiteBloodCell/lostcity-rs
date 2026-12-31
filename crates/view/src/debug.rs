//! The commands that the original client handles by itself.

use crate::interface::Painter;
use lc_client::Session;
use std::{collections::VecDeque, time::Instant};

const YELLOW: u32 = 0xffff00;
const RED: u32 = 0xff0000;
/// Frames per second that the original aims for, and how many it averages over.
const FULL_RATE: u32 = 50;
const FRAMES: usize = 10;
/// Staff level that may use the commands that disturb the client.
const ADMIN: u8 = 2;

/// Something for whoever runs the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// To lose the connection, as if the network had failed.
    Drop,
    /// To download all music.
    Music,
}

pub(crate) struct Debug {
    pub shown: bool,
    pub rate: u32,
    pub memory: Option<i64>,
    pub request: Option<Request>,
    /// When the last frames were drawn.
    frames: VecDeque<Instant>,
    drawn: u64,
}

impl Default for Debug {
    fn default() -> Self {
        Debug { shown: false, rate: FULL_RATE, memory: None, request: None, frames: VecDeque::new(), drawn: 0 }
    }
}

impl Debug {
    /// Takes note of a new frame.
    pub fn count(&mut self) {
        self.drawn += 1;
        self.frames.push_back(Instant::now());
        if self.frames.len() > FRAMES + 1 {
            self.frames.pop_front();
        }
    }

    /// Frames per second of late.
    fn fps(&self) -> u32 {
        let (Some(first), Some(last)) = (self.frames.front(), self.frames.back()) else { return 0 };
        let took = (*last - *first).as_secs_f64();
        if took == 0.0 { 0 } else { ((self.frames.len() - 1) as f64 / took).round() as u32 }
    }

    pub fn draw(&self, p: &mut Painter) {
        if !self.shown {
            return;
        }
        let (font, fps) = (&p.art.fonts[1], self.fps());
        font.draw_right(p.canvas, &format!("Fps:{fps}"), 507, 20, if fps < 15 { RED } else { YELLOW }, true);
        if let Some(memory) = self.memory {
            font.draw_right(p.canvas, &format!("Mem:{memory}k"), 507, 35, YELLOW, true);
        }
    }

    /// Does what a command says, without its colons. Returns whether the server should not hear of it.
    pub fn command(&mut self, session: &Session, command: &str) -> bool {
        if session.game().staff_level == ADMIN {
            match command {
                "clientdrop" => self.request = Some(Request::Drop),
                "prefetchmusic" => self.request = Some(Request::Music),
                "lag" => self.explain(session),
                _ => {}
            }
        }
        match command {
            "fpson" => self.shown = true,
            "fpsoff" => self.shown = false,
            _ => match command.strip_prefix("fps ") {
                // The original waits for ever at a rate of 0.
                Some(rate) => self.rate = rate.trim().parse().unwrap_or(FULL_RATE).clamp(1, FULL_RATE),
                None => return false,
            },
        }
        true
    }

    fn explain(&self, session: &Session) {
        let traffic = session.traffic();
        eprintln!("============");
        eprintln!("loop-cycle:{}", session.cycle());
        eprintln!("draw-cycle:{}", self.drawn);
        eprintln!("packets:{} bytes:{}", traffic.packets_in, traffic.bytes_in);
        eprintln!("fps:{} of {}", self.fps(), self.rate);
        let ages: Vec<_> = self.frames.iter().rev().map(|f| f.elapsed().as_millis().to_string()).collect();
        eprintln!("frames, in ms ago: {}", ages.join(" "));
    }
}
