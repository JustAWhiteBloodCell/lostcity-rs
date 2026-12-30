//! The world's end of a connection. Whoever moves the bytes works on the [`Line`] from another thread.

use lc_io::{Isaac, Writer};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

/// What a client can send at most before it is read.
const INPUT: usize = 65535;
/// What a client can leave unread at most.
const OUTPUT: usize = 4 << 20;

pub struct Line {
    input: Mutex<VecDeque<u8>>,
    output: Mutex<Vec<u8>>,
    /// Nothing more will come, or should be sent after what is waiting.
    closed: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Line {
    /// `wake` is called whenever there is something to send, or the line was closed.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Line { input: Mutex::default(), output: Mutex::default(), closed: AtomicBool::new(false), wake: Box::new(wake) })
    }
    /// Takes in what a client sent. False if it sent more than anybody would.
    pub fn receive(&self, data: &[u8]) -> bool {
        let mut input = lock(&self.input);
        input.extend(data);
        input.len() <= INPUT
    }
    /// What there is to be sent.
    pub fn outgoing(&self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.output))
    }
    pub fn send(&self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let mut output = lock(&self.output);
        output.extend(data);
        let waiting = output.len();
        drop(output);
        if waiting > OUTPUT {
            self.close();
        }
        (self.wake)();
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        (self.wake)();
    }
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    pub fn waiting(&self) -> usize {
        lock(&self.input).len()
    }
    /// Exactly this many bytes, or nothing yet.
    pub fn take(&self, count: usize) -> Option<Vec<u8>> {
        let mut input = lock(&self.input);
        (input.len() >= count).then(|| input.drain(..count).collect())
    }
}

/// How long what follows an opcode is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Fixed(usize),
    /// The first byte says it.
    Byte,
    /// The first two bytes say it.
    Short,
}

pub struct Socket {
    /// Names this visit in the logs.
    pub session: String,
    pub address: String,
    pub line: Arc<Line>,
    decoder: Isaac,
    encoder: Isaac,
    /// The packet that is coming in: its opcode, and how much of it is still to come.
    opcode: Option<u8>,
    size: Size,
    out: Vec<u8>,
    pub bytes_in: usize,
    pub bytes_out: usize,
}

impl Socket {
    pub fn new(session: String, address: String, line: Arc<Line>, seed: [u32; 4]) -> Self {
        let theirs = seed.map(|s| s.wrapping_add(50));
        Socket {
            session,
            address,
            line,
            decoder: Isaac::new(&seed),
            encoder: Isaac::new(&theirs),
            opcode: None,
            size: Size::Fixed(0),
            out: Vec::new(),
            bytes_in: 0,
            bytes_out: 0,
        }
    }

    /// The next packet, if all of it has come. An opcode without a size closes the connection.
    pub fn read(&mut self, size_of: impl Fn(u8) -> Option<Size>) -> Option<(u8, Vec<u8>)> {
        let opcode = match self.opcode {
            Some(opcode) => opcode,
            None => {
                let opcode = self.line.take(1)?[0].wrapping_sub(self.decoder.next_u32() as u8);
                let Some(size) = size_of(opcode) else {
                    self.line.close();
                    return None;
                };
                (self.opcode, self.size) = (Some(opcode), size);
                opcode
            }
        };
        self.size = match self.size {
            Size::Byte => Size::Fixed(self.line.take(1)?[0] as usize),
            Size::Short => {
                let size = self.line.take(2)?;
                Size::Fixed((size[0] as usize) << 8 | size[1] as usize)
            }
            fixed => fixed,
        };
        let Size::Fixed(size) = self.size else { return None };
        if size > 1600 {
            self.line.close();
            return None;
        }
        let data = self.line.take(size)?;
        self.opcode = None;
        self.bytes_in += size + 1;
        Some((opcode, data))
    }

    /// Something from before packets, such as the answer to a login.
    pub fn raw(&mut self, data: &[u8]) {
        self.out.extend(data);
    }

    pub fn write(&mut self, Packet(opcode, size): Packet, body: impl FnOnce(&mut Writer)) {
        let mut w = Writer::default();
        body(&mut w);
        let start = self.out.len();
        self.out.push(opcode.wrapping_add(self.encoder.next_u32() as u8));
        match size {
            Size::Fixed(size) => debug_assert_eq!(size, w.data.len(), "packet {opcode}"),
            Size::Byte => self.out.push(w.data.len() as u8),
            Size::Short => self.out.extend((w.data.len() as u16).to_be_bytes()),
        }
        self.out.extend(w.data);
        self.bytes_out += self.out.len() - start;
    }

    pub fn flush(&mut self) {
        self.line.send(&std::mem::take(&mut self.out));
    }
    pub fn close(&mut self) {
        self.flush();
        self.line.close();
    }
}

/// An opcode and the size of what follows it.
#[derive(Clone, Copy, Debug)]
pub struct Packet(pub u8, pub Size);

macro_rules! packets {
    ($($name:ident = $opcode:literal, $size:expr;)*) => {
        $(pub const $name: Packet = Packet($opcode, $size);)*
    };
}

/// What the server sends.
pub mod to_client {
    use super::{Packet, Size::*};
    packets! {
        IF_OPENCHAT = 81, Fixed(2);
        IF_OPENMAIN_SIDE = 55, Fixed(4);
        IF_CLOSE = 23, Fixed(0);
        IF_SETTAB = 63, Fixed(3);
        IF_SETTAB_ACTIVE = 189, Fixed(1);
        IF_OPENMAIN = 119, Fixed(2);
        IF_OPENSIDE = 252, Fixed(2);
        IF_OPENOVERLAY = 127, Fixed(2);
        IF_SETCOLOUR = 160, Fixed(4);
        IF_SETHIDE = 138, Fixed(3);
        IF_SETOBJECT = 18, Fixed(6);
        IF_SETMODEL = 222, Fixed(4);
        IF_SETANIM = 211, Fixed(4);
        IF_SETPLAYERHEAD = 30, Fixed(2);
        IF_SETTEXT = 59, Short;
        IF_SETNPCHEAD = 244, Fixed(4);
        IF_SETPOSITION = 79, Fixed(6);
        IF_SETSCROLLPOS = 184, Fixed(4);
        TUT_FLASH = 181, Fixed(1);
        TUT_OPEN = 12, Fixed(2);
        UPDATE_INV_STOP_TRANSMIT = 28, Fixed(2);
        UPDATE_INV_FULL = 107, Short;
        UPDATE_INV_PARTIAL = 76, Short;
        CAM_LOOKAT = 82, Fixed(6);
        CAM_MOVETO = 73, Fixed(6);
        CAM_SHAKE = 208, Fixed(4);
        CAM_RESET = 133, Fixed(0);
        NPC_INFO = 65, Short;
        PLAYER_INFO = 188, Short;
        FRIENDLIST_LOADED = 235, Fixed(1);
        MESSAGE_GAME = 196, Byte;
        UPDATE_IGNORELIST = 47, Short;
        CHAT_FILTER_SETTINGS = 13, Fixed(3);
        MESSAGE_PRIVATE = 243, Byte;
        UPDATE_FRIENDLIST = 168, Fixed(9);
        UNSET_MAP_FLAG = 164, Fixed(0);
        UPDATE_RUNWEIGHT = 46, Fixed(2);
        HINT_ARROW = 115, Fixed(6);
        UPDATE_REBOOT_TIMER = 204, Fixed(2);
        UPDATE_STAT = 154, Fixed(6);
        UPDATE_RUNENERGY = 195, Fixed(1);
        RESET_ANIMS = 201, Fixed(0);
        UPDATE_PID = 120, Fixed(3);
        LAST_LOGIN_INFO = 253, Fixed(10);
        LOGOUT = 121, Fixed(0);
        P_COUNTDIALOG = 35, Fixed(0);
        SET_MULTIWAY = 247, Fixed(1);
        SET_PLAYER_OP = 21, Byte;
        MINIMAP_TOGGLE = 136, Fixed(1);
        REBUILD_NORMAL = 219, Fixed(4);
        VARP_SMALL = 75, Fixed(3);
        VARP_LARGE = 97, Fixed(6);
        RESET_CLIENT_VARCACHE = 172, Fixed(0);
        SYNTH_SOUND = 177, Fixed(5);
        MIDI_SONG = 187, Fixed(2);
        MIDI_JINGLE = 29, Fixed(4);
        ZONE_PARTIAL_FOLLOWS = 155, Fixed(2);
        ZONE_FULL_FOLLOWS = 144, Fixed(2);
        ZONE_PARTIAL_ENCLOSED = 112, Short;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_in_pieces() {
        let seed = [1, 2, 3, 4];
        let line = Line::new(|| {});
        let mut socket = Socket::new("s".into(), "127.0.0.1".into(), line.clone(), seed);
        let mut keys = Isaac::new(&seed);
        let size_of = |op| match op {
            7 => Some(Size::Byte),
            8 => Some(Size::Fixed(0)),
            _ => None,
        };
        line.receive(&[7u8.wrapping_add(keys.next_u32() as u8), 2]);
        assert_eq!(socket.read(size_of), None);
        line.receive(&[5]);
        assert_eq!(socket.read(size_of), None);
        line.receive(&[6, 8u8.wrapping_add(keys.next_u32() as u8)]);
        assert_eq!(socket.read(size_of), Some((7, vec![5, 6])));
        assert_eq!(socket.read(size_of), Some((8, vec![])));
        line.receive(&[9]);
        assert_eq!(socket.read(size_of), None);
        assert!(line.is_closed());

        socket.write(to_client::MESSAGE_GAME, |w| w.pstr("hi"));
        socket.flush();
        assert_eq!(line.outgoing()[1..], [3, b'h', b'i', 10]);
    }
}
