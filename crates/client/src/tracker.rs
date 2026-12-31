//! What the original tells the server about the mouse, the camera and the window. Only someone who plays by hand has
//! these, so that sessions of scripts never send any of it.

use crate::{CYCLE_MS, Session, prot::client};
use lc_io::Writer;

/// Milliseconds between looks at the mouse, and between two clicks as the server counts them.
const SAMPLE_MS: i64 = 50;
/// Looks that go in one packet at least, unless there is a click, and how many are kept at most.
const BATCH: usize = 40;
const KEPT: usize = 500;
/// Where a packet with looks ends.
const FULL: usize = 240;
/// Cycles between two reports of the camera.
const CAMERA_PAUSE: i64 = 20;
/// Size of the screen.
const WIDTH: i32 = 765;
const HEIGHT: i32 = 503;

/// What the hands of a player do right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hands {
    /// Where the mouse is on the screen, or -1, -1 if it is elsewhere.
    pub mouse: (i32, i32),
    /// A button that just went down there, and whether it is the right one.
    pub click: Option<bool>,
    /// Pitch and yaw of the camera while a key turns it.
    pub turning: Option<(i32, i32)>,
    /// Whether the player looks at this session.
    pub focused: bool,
}

/// What has been reported of a session since its login.
#[derive(Debug)]
pub(crate) struct Tracker {
    /// Whether the server wants to know how the mouse moves.
    pub mouse: bool,
    looks: Vec<(i32, i32)>,
    /// When the mouse was last looked at, in milliseconds.
    looked: Option<i64>,
    last: (i32, i32),
    /// Looks since then that found the mouse at the same place.
    still: i32,
    clicked: Option<i64>,
    camera_at: i64,
    turned: Option<(i32, i32)>,
    focused: bool,
}

impl Default for Tracker {
    fn default() -> Self {
        Tracker { mouse: false, looks: Vec::new(), looked: None, last: (0, 0), still: 0, clicked: None, camera_at: 0, turned: None, focused: true }
    }
}

fn on_screen((x, y): (i32, i32)) -> i32 {
    y.clamp(0, HEIGHT - 1) * WIDTH + x.clamp(0, WIDTH - 1)
}

impl Tracker {
    fn report(&mut self, out: &mut Writer, hands: Hands, cycle: i64) {
        let now = cycle * CYCLE_MS as i64;
        if self.mouse {
            let since = self.looked.map_or(1, |then| now / SAMPLE_MS - then / SAMPLE_MS);
            let room = KEPT - self.looks.len();
            self.looks.extend(std::iter::repeat_n(hands.mouse, (since.max(0) as usize).min(room)));
            if hands.click.is_some() || self.looks.len() >= BATCH {
                self.send_looks(out);
            }
        }
        self.looked = Some(now);
        if let Some(right) = hands.click {
            let since = self.clicked.map_or(4095, |then| ((now - then) / SAMPLE_MS).min(4095)) as i32;
            self.clicked = Some(now);
            out.op(client::EVENT_MOUSE_CLICK);
            out.p4((since << 20) + ((right as i32) << 19) + on_screen(hands.mouse));
        }
        if hands.turning.is_some() {
            self.turned = hands.turning;
        }
        if cycle >= self.camera_at
            && let Some((pitch, yaw)) = self.turned.take()
        {
            self.camera_at = cycle + CAMERA_PAUSE;
            out.op(client::EVENT_CAMERA_POSITION);
            out.p2(pitch);
            out.p2(yaw);
        }
        if hands.focused != self.focused {
            self.focused = hands.focused;
            out.op(client::EVENT_APPLET_FOCUS);
            out.p1(hands.focused as i32);
        }
    }

    fn send_looks(&mut self, out: &mut Writer) {
        let mut data = Writer::default();
        let mut used = 0;
        for &at in &self.looks {
            if data.data.len() >= FULL {
                break;
            }
            used += 1;
            let gone = at == (-1, -1);
            let (at, place) = if gone { (at, 0x7ffff) } else { ((at.0.clamp(0, WIDTH - 1), at.1.clamp(0, HEIGHT - 1)), on_screen(at)) };
            if at == self.last {
                self.still = (self.still + 1).min(2047);
                continue;
            }
            let (dx, dy) = (at.0 - self.last.0, at.1 - self.last.1);
            let still = std::mem::take(&mut self.still);
            self.last = at;
            let near = |d: i32| (-32..=31).contains(&d);
            if still >= 8 {
                data.p4((0xc000_0000u32 as i32).wrapping_add((still << 19) + place));
            } else if near(dx) && near(dy) {
                data.p2((still << 12) + ((dx + 32) << 6) + dy + 32);
            } else {
                data.p3(0x800000 + (still << 19) + place);
            }
        }
        self.looks.drain(..used);
        out.op(client::EVENT_MOUSE_MOVE);
        out.sized(|w| w.data.extend(&data.data));
    }
}

impl Session {
    /// Tells the server what the hands of the player do, as the original does. Call this every cycle for someone who
    /// plays by hand, and with a click before acting on it.
    pub fn watch(&mut self, hands: Hands) {
        if self.is_in_game() {
            let mouse = self.mouse_wanted;
            let tracker = self.tracker.get_or_insert_with(|| Box::new(Tracker { mouse, ..Tracker::default() }));
            tracker.report(&mut self.out, hands, self.now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hands, Tracker};
    use crate::prot::client::*;
    use lc_io::Writer;

    fn sent(t: &mut Tracker, hands: Hands, cycle: i64) -> Vec<u8> {
        let mut out = Writer::default();
        t.report(&mut out, hands, cycle);
        out.data
    }

    const STILL: Hands = Hands { mouse: (0, 0), click: None, turning: None, focused: true };

    #[test]
    fn clicks_and_focus() {
        let mut t = Tracker::default();
        assert_eq!(sent(&mut t, STILL, 1000), []);
        let click = Hands { mouse: (10, 2), click: Some(false), ..STILL };
        assert_eq!(sent(&mut t, click, 1000), [EVENT_MOUSE_CLICK, 0xff, 0xf0, 0x06, 0x04]);
        // 200 ms later, with the right button, and outside the screen.
        let click = Hands { mouse: (-5, 900), click: Some(true), ..STILL };
        let place: i32 = 502 * 765;
        assert_eq!(sent(&mut t, click, 1010), [&[EVENT_MOUSE_CLICK][..], &((4 << 20) + (1 << 19) + place).to_be_bytes()].concat());
        let away = Hands { focused: false, ..STILL };
        assert_eq!([sent(&mut t, away, 1011), sent(&mut t, away, 1012), sent(&mut t, STILL, 1013)], [vec![EVENT_APPLET_FOCUS, 0], vec![], vec![EVENT_APPLET_FOCUS, 1]]);
    }

    #[test]
    fn the_camera_is_reported_at_times() {
        let mut t = Tracker::default();
        let turn = |yaw| Hands { turning: Some((200, yaw)), ..STILL };
        assert_eq!(sent(&mut t, turn(300), 100), [EVENT_CAMERA_POSITION, 0, 200, 1, 44]);
        assert_eq!(sent(&mut t, turn(301), 101), []);
        assert_eq!(sent(&mut t, STILL, 119), []);
        // Where it went meanwhile is not forgotten.
        assert_eq!(sent(&mut t, STILL, 120), [EVENT_CAMERA_POSITION, 0, 200, 1, 45]);
        assert_eq!(sent(&mut t, STILL, 200), []);
    }

    #[test]
    fn the_mouse_is_only_tracked_when_asked() {
        let mut t = Tracker { mouse: true, ..Tracker::default() };
        let at = |x, y| Hands { mouse: (x, y), ..STILL };
        // Looks at 5, 8 and 10 cycles find a small step, a large one, and that the mouse left.
        assert_eq!([sent(&mut t, at(3, 1), 5), sent(&mut t, at(300, 1), 8), sent(&mut t, at(-1, -1), 10)], [vec![], vec![], vec![]]);
        let click = Hands { mouse: (300, 1), click: Some(false), ..STILL };
        let all = sent(&mut t, click, 10);
        let small = ((3 + 32) << 6) + 1 + 32;
        let large = 0x800000 + 765 + 300;
        let gone = 0x800000 + 0x7ffff;
        let mut expected = vec![EVENT_MOUSE_MOVE, 8];
        expected.extend([(small >> 8) as u8, small as u8]);
        for v in [large, gone] {
            expected.extend([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
        assert_eq!(all[..10], expected);
        assert_eq!(all[10], EVENT_MOUSE_CLICK);
        // Forty looks at the same place say nothing, but are counted for what comes next.
        assert_eq!(sent(&mut t, at(-1, -1), 110), [EVENT_MOUSE_MOVE, 0]);
        let long = sent(&mut t, Hands { mouse: (0, 0), click: Some(false), ..STILL }, 113);
        assert_eq!(long[..6], [&[EVENT_MOUSE_MOVE, 4][..], &(0xc000_0000u32 + (40 << 19)).to_be_bytes()].concat());

        let mut t = Tracker::default();
        assert_eq!(sent(&mut t, at(3, 1), 5000), []);
    }

    #[test]
    fn much_movement_takes_several_packets() {
        let mut t = Tracker { mouse: true, ..Tracker::default() };
        t.looks = (0..400).map(|i| (i % 2 * 700, 100)).collect();
        let mut packets = 0;
        while !t.looks.is_empty() {
            let mut out = Writer::default();
            t.send_looks(&mut out);
            assert_eq!(out.data.len(), out.data[1] as usize + 2);
            packets += 1;
        }
        assert_eq!(packets, 5);
    }
}
