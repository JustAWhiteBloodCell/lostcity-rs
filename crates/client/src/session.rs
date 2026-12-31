use crate::{
    Event, Game, LoginError, ProtocolError,
    prot::{REVISION, SIZES, client},
    tracker::Tracker,
    watched::Watched,
};
use lc_cache::{Assets, SceneLookup};
use lc_io::{Isaac, Reader, Writer, rsa_encrypt, text};
use std::{
    collections::VecDeque,
    hash::{BuildHasher, Hasher, RandomState},
    sync::Arc,
};

#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// Public key that login blocks are encrypted with, in decimal.
const RSA_EXPONENT: &str = "58778699976184461502525193738213253649000149147835990136706041084440742975821";
const RSA_MODULUS: &str = "7162900525229798032761816791230527296329313291232324290237849263501208207972894053929065636522363163621000728841182238772712427862772219676577293600221789";

#[derive(Clone)]
pub struct Options {
    /// RSA exponent and modulus in decimal, if the server does not use the stock key.
    pub rsa: Option<(String, String)>,
    /// Keep interpolated positions and animation frames up to date, for a renderer.
    pub animate: bool,
    /// Longest silence before telling the server that the session is alive. It gives up on a client
    /// after 30 to 60 seconds; the original sends something every second.
    pub keepalive_ms: u64,
    /// The world is one of rs-sdk: levels take less experience, and chat may be longer.
    pub rs_sdk: bool,
    /// Chat messages to remember.
    pub history: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { rsa: None, animate: false, keepalive_ms: 5_000, rs_sdk: false, history: 100 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Login(LoginError),
    Protocol(ProtocolError),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Failure::Login(e) => e.fmt(f),
            Failure::Protocol(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for Failure {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    LoggingIn,
    InGame,
    /// The server ended the session properly.
    LoggedOut,
    Failed(Failure),
}

/// Counters for benchmarks and for checking the decoder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    pub bytes_in: u64,
    pub packets_in: u64,
    /// Packets that had bytes left after decoding. Anything but zero is a decoder bug.
    pub leftovers: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Eight ignored bytes and a response code.
    Greeting,
    Seed,
    Response,
    /// Staff level and whether the mouse is tracked.
    Welcome,
    Packets,
}

/// Remembers a packet whose body has not fully arrived.
#[derive(Clone, Copy)]
struct Header {
    opcode: u8,
    size: usize,
}

pub struct Session {
    /// Whether to run to what is used, as with the control key held.
    pub hurry: bool,
    pub(crate) assets: Arc<Assets>,
    credentials: Credentials,
    pub(crate) options: Options,
    status: Status,
    stage: Stage,
    reconnecting: bool,
    input: Vec<u8>,
    cipher: Option<Box<Isaac>>,
    header: Option<Header>,
    previous: [u8; 2],
    pub(crate) out: Writer,
    last_sent: u64,
    pub(crate) events: VecDeque<Event>,
    pub(crate) now: i64,
    pub(crate) game: Watched<Game>,
    traffic: Traffic,
    /// Whether the server wants to know how the mouse moves, and what has been told of someone who has one.
    pub(crate) mouse_wanted: bool,
    pub(crate) tracker: Option<Box<Tracker>>,
}

fn random_u32() -> u32 {
    // The standard library seeds this from the operating system.
    RandomState::new().build_hasher().finish() as u32
}

impl Session {
    /// Starts logging in: the first bytes to send are ready in [`Session::output`].
    pub fn new(assets: Arc<Assets>, credentials: Credentials, options: Options) -> Self {
        let mut session = Session {
            hurry: false,
            game: Watched::new(Game::new(&assets)),
            assets,
            credentials,
            options,
            status: Status::LoggingIn,
            stage: Stage::Greeting,
            reconnecting: false,
            input: Vec::new(),
            cipher: None,
            header: None,
            previous: [0; 2],
            out: Writer::default(),
            last_sent: 0,
            events: VecDeque::new(),
            now: 0,
            traffic: Traffic::default(),
            mouse_wanted: false,
            tracker: None,
        };
        session.greet();
        session
    }

    /// Starts over on a new connection, resuming the game if the server still has the character.
    pub fn reconnect(&mut self) {
        self.reconnecting = self.stage == Stage::Packets && self.status == Status::InGame || self.reconnecting && self.status == Status::LoggingIn;
        self.status = Status::LoggingIn;
        self.input.clear();
        self.header = None;
        self.cipher = None;
        self.greet();
    }

    fn greet(&mut self) {
        self.stage = Stage::Greeting;
        self.out = Writer::default();
        self.out.p1(14);
        self.out.p1((text::to_userhash(&self.credentials.username) >> 16) as i32 & 0x1f);
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn is_in_game(&self) -> bool {
        self.status == Status::InGame
    }

    pub fn username(&self) -> &str {
        &self.credentials.username
    }

    pub fn game(&self) -> &Game {
        &self.game
    }

    /// What is kept to look back at. Whoever looks says what to keep.
    pub fn record_mut(&mut self) -> &mut crate::Record {
        &mut self.game.record
    }

    /// Goes up with every change to the game, by the server or by an action, but not when things only
    /// move between tiles or finish an animation. What is computed from the game can be kept until then.
    pub fn revision(&self) -> u64 {
        self.game.revision()
    }

    pub fn assets(&self) -> &Arc<Assets> {
        &self.assets
    }

    pub fn traffic(&self) -> Traffic {
        self.traffic
    }

    /// Current time in client cycles, as of the last call that passed the time.
    pub fn cycle(&self) -> i64 {
        self.now
    }

    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Bytes to send. Remove what was written.
    pub fn output(&mut self) -> &mut Vec<u8> {
        &mut self.out.data
    }

    /// Handles bytes from the server. `now_ms` is any monotonic clock, shared by all calls.
    pub fn receive(&mut self, bytes: &[u8], now_ms: u64) {
        self.set_time(now_ms);
        self.traffic.bytes_in += bytes.len() as u64;
        if self.input.is_empty() {
            let used = self.consume(bytes, now_ms);
            self.input.extend_from_slice(&bytes[used..]);
        } else {
            let mut input = std::mem::take(&mut self.input);
            input.extend_from_slice(bytes);
            let used = self.consume(&input, now_ms);
            input.drain(..used);
            self.input = input;
        }
    }

    /// Lets time pass: keeps the connection alive and advances timed changes. Calling it a few times
    /// a second is plenty, unless the session is drawn.
    pub fn tick(&mut self, now_ms: u64) {
        self.set_time(now_ms);
        if self.status != Status::InGame {
            return;
        }
        if !self.out.data.is_empty() {
            self.last_sent = now_ms;
        } else if now_ms.saturating_sub(self.last_sent) >= self.options.keepalive_ms {
            self.out.op(client::NO_TIMEOUT);
            self.last_sent = now_ms;
        }
    }

    pub fn is_animated(&self) -> bool {
        self.options.animate
    }

    /// Starts or stops keeping up what only a renderer needs, at any time.
    pub fn set_animated(&mut self, animate: bool) {
        if animate != self.options.animate {
            self.game.quietly().animate(animate, self.now, &self.assets.config);
        }
        self.options.animate = animate;
    }

    fn set_time(&mut self, now_ms: u64) {
        let now = (now_ms / crate::CYCLE_MS) as i64;
        if now <= self.now {
            return;
        }
        let assets = self.assets.clone();
        if self.options.animate {
            // After a long pause only the end result matters.
            for cycle in (self.now + 1).max(now - 500)..=now {
                crate::motion::advance(self.game.quietly(), cycle, &assets.config);
            }
        }
        self.now = now;
        if self.game.quietly().advance(now, &assets.config) {
            self.game.touch();
        }
    }

    /// Processes whole messages and returns how many bytes they took.
    fn consume(&mut self, data: &[u8], now_ms: u64) -> usize {
        let mut pos = 0;
        while matches!(self.status, Status::LoggingIn | Status::InGame) {
            let rest = &data[pos..];
            let used = if self.stage == Stage::Packets { self.packet(rest) } else { self.login_step(rest, now_ms) };
            match used {
                Some(n) => pos += n,
                None => return pos,
            }
        }
        data.len()
    }

    fn login_step(&mut self, data: &[u8], now_ms: u64) -> Option<usize> {
        match self.stage {
            Stage::Greeting => {
                let code = *data.get(8)?;
                if code == 0 { self.stage = Stage::Seed } else { self.respond(code, now_ms) }
                Some(9)
            }
            Stage::Seed => {
                let seed = data.first_chunk::<8>()?;
                self.send_login(i64::from_be_bytes(*seed));
                Some(8)
            }
            Stage::Response => {
                self.respond(*data.first()?, now_ms);
                Some(1)
            }
            Stage::Welcome => {
                let [staff, tracked] = *data.first_chunk::<2>()?;
                self.game.staff_level = staff;
                (self.mouse_wanted, self.tracker) = (tracked == 1, None);
                self.enter(now_ms);
                Some(2)
            }
            Stage::Packets => None,
        }
    }

    fn respond(&mut self, code: u8, now_ms: u64) {
        match code {
            2 => {
                let revision = self.game.loc_revision + 1;
                *self.game = Game { loc_revision: revision, ..Game::new(&self.assets) };
                self.game.quietly().animate(self.options.animate, self.now, &self.assets.config);
                self.stage = Stage::Welcome;
            }
            15 => self.enter(now_ms),
            _ => self.status = Status::Failed(Failure::Login(LoginError(code))),
        }
    }

    fn enter(&mut self, now_ms: u64) {
        self.stage = Stage::Packets;
        self.status = Status::InGame;
        self.reconnecting = false;
        self.last_sent = now_ms;
        self.game.reboot_at = None;
        self.events.push_back(Event::LoggedIn);
    }

    fn send_login(&mut self, server_seed: i64) {
        let mut seed = [random_u32() % 99_999_999, random_u32() % 99_999_999, (server_seed >> 32) as u32, server_seed as u32];
        let mut block = Writer::default();
        block.p1(10);
        for s in seed {
            block.p4(s as i32);
        }
        block.p4(1337);
        block.pstr(&self.credentials.username);
        block.pstr(&self.credentials.password);
        let (e, n) = self.options.rsa.as_ref().map_or((RSA_EXPONENT, RSA_MODULUS), |(e, n)| (e, n));
        // Only a malformed custom key fails, which the server then reports as a bad login.
        let block = rsa_encrypt(&block.data, e, n).unwrap_or_default();

        self.out.p1(if self.reconnecting { 18 } else { 16 });
        self.out.sized(|w| {
            w.p1(255);
            w.p2(REVISION);
            w.p1(0);
            for crc in self.assets.checksums {
                w.p4(crc);
            }
            w.sized(|w| w.data.extend(&block));
        });
        self.out.cipher = Some(Box::new(Isaac::new(&seed)));
        for s in &mut seed {
            *s = s.wrapping_add(50);
        }
        self.cipher = Some(Box::new(Isaac::new(&seed)));
        self.stage = Stage::Response;
    }

    fn packet(&mut self, data: &[u8]) -> Option<usize> {
        let mut used = 0;
        let header = match self.header {
            Some(h) => h,
            None => {
                // The cipher may only advance once per packet, so wait for the whole header first.
                let raw = *data.first()?;
                let opcode = raw.wrapping_sub(self.cipher.as_ref().map_or(0, |c| c.peek() as u8));
                let (length, size) = match SIZES[opcode as usize] {
                    -1 => (1, *data.get(1)? as usize),
                    -2 => (2, u16::from_be_bytes([*data.get(1)?, *data.get(2)?]) as usize),
                    n => (0, n as usize),
                };
                if let Some(c) = &mut self.cipher {
                    c.next_u32();
                }
                used = 1 + length;
                self.header = Some(Header { opcode, size });
                Header { opcode, size }
            }
        };
        let Some(body) = data.get(used..used + header.size) else {
            // Keep the parsed header, so that its bytes are not looked at twice.
            return (used > 0).then_some(used);
        };
        self.header = None;
        self.traffic.packets_in += 1;
        let mut r = Reader::new(body);
        if let Err(reason) = self.decode(header.opcode, &mut r).and_then(|()| if r.overrun() { Err("body too short") } else { Ok(()) }) {
            let error = ProtocolError { reason, opcode: header.opcode, size: header.size, previous: self.previous };
            self.status = Status::Failed(Failure::Protocol(error));
        }
        if r.remaining() > 0 && self.status == Status::InGame {
            self.traffic.leftovers += 1;
        }
        self.previous = [header.opcode, self.previous[0]];
        Some(used + header.size)
    }

    pub(crate) fn end(&mut self) {
        self.status = Status::LoggedOut;
        self.events.push_back(Event::LoggedOut);
    }

    /// Enters the scene the server sent us to if its map files are there, and otherwise returns which
    /// ones to give to [`Assets::add_map`]. Call this after every [`Session::receive`].
    pub fn load_scene(&mut self) -> Vec<u16> {
        if self.game.scene.is_some() || self.game.awaiting_players || self.game.centre_zone == (0, 0) || self.status != Status::InGame {
            return Vec::new();
        }
        match self.assets.scene(self.game.centre_zone) {
            SceneLookup::Missing(files) => files,
            SceneLookup::Ready(scene) => {
                self.game.enter_scene(scene, &self.assets.config);
                self.out.op(client::MAP_BUILD_COMPLETE);
                self.events.push_back(Event::SceneReady);
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_cache::Archives;
    use std::{fs, path::Path};

    fn assets() -> Option<Arc<Assets>> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.harness/engine/data/pack/client");
        let get = |name| fs::read(dir.join(name)).map_err(|_| eprintln!("skipped: no {name} in {}", dir.display())).ok();
        let archives = Archives { checksums: [0; 9], config: get("config")?, interface: get("interface")?, versionlist: get("versionlist")?, wordenc: None };
        Some(Arc::new(Assets::new(archives).unwrap()))
    }

    fn in_game(assets: &Arc<Assets>, animate: bool) -> Session {
        let credentials = Credentials { username: "test".into(), password: "test".into() };
        let mut session = Session::new(assets.clone(), credentials, Options { animate, ..Options::default() });
        session.enter(0);
        session
    }

    #[test]
    fn a_map_that_is_on_its_way_counts_as_loading() {
        let Some(assets) = assets() else { return };
        let mut session = in_game(&assets, false);
        assert!(!session.game.is_loading());
        session.receive(&[crate::prot::server::REBUILD_NORMAL, 1, 146, 1, 146], 0);
        assert!(session.is_in_game() && session.game.is_loading());
        session.game.awaiting_players = false;
        for file in session.load_scene() {
            assets.add_map(file, None).unwrap();
        }
        session.load_scene();
        assert!(!session.game.is_loading());
    }

    #[test]
    fn revisions_count_changes_only() {
        let Some(assets) = assets() else { return };
        let mut session = in_game(&assets, true);
        let mut changed = |act: &mut dyn FnMut(&mut Session)| {
            let before = session.revision();
            act(&mut session);
            session.revision() != before
        };
        assert!(!changed(&mut |s| s.tick(5000)));
        assert!(!changed(&mut |s| _ = (s.next_event(), s.game().npc(1).is_some(), s.dialogue().len())));
        assert!(changed(&mut |s| s.receive(&[195, 42], 5000)));
        assert!(changed(&mut |s| s.select_tab(4)));
        assert!(changed(&mut |s| s.scroll(1, 4)));
        assert!(changed(&mut |s| s.notice("hello")));
    }

    #[test]
    fn interfaces_change_where_they_are_told_to() {
        use crate::prot::server::*;
        let Some(assets) = assets() else { return };
        let mut session = in_game(&assets, false);
        let packets: [(u8, &[u8]); 5] = [
            (IF_SETHIDE, &[1, 2, 1]),
            (IF_SETMODEL, &[1, 3, 0, 9]),
            (IF_SETNPCHEAD, &[1, 4, 0, 8]),
            (IF_SETANIM, &[1, 5, 0, 7]),
            (IF_SETPOSITION, &[1, 6, 0, 5, 0, 6]),
        ];
        for (opcode, body) in packets {
            session.decode(opcode, &mut Reader::new(body)).unwrap();
        }
        let changes = |component: u16| session.game.ui.overrides.get(&component).unwrap();
        assert_eq!(changes(258).hide, Some(true));
        assert!(matches!(changes(259).model, Some(crate::ModelRef::Model(9))));
        assert!(matches!(changes(260).model, Some(crate::ModelRef::NpcHead(8))));
        assert_eq!((changes(261).anim, changes(262).position), (Some(7), Some((5, 6))));
    }

    #[test]
    fn packets_may_arrive_in_pieces() {
        let Some(assets) = assets() else { return };
        // Run energy, a message, and a varp, without a cipher.
        let stream = [195, 42, 196, 6, b'H', b'e', b'l', b'l', b'o', 10, 97, 0, 5, 0, 1, 0, 0];
        for size in 1..=stream.len() {
            let mut session = in_game(&assets, false);
            for piece in stream.chunks(size) {
                session.receive(piece, 0);
            }
            assert_eq!(session.status(), &Status::InGame);
            assert_eq!((session.game.run_energy, session.game.messages[0].text.as_str(), session.game.varps[5]), (42, "Hello", 65536));
            assert_eq!((session.traffic.packets_in, session.traffic.leftovers, session.input.len()), (3, 0, 0));
        }
    }

    #[test]
    fn animates_from_where_everyone_is() {
        let Some(assets) = assets() else { return };
        let mut session = in_game(&assets, false);
        let me = &mut session.game.me.entity;
        me.teleport(true, (3200, 3200), &assets.config);
        for _ in 0..3 {
            me.step(false, 4, &assets.config);
        }
        session.set_animated(true);
        let me = &session.game.me.entity;
        assert_eq!((me.tile(), me.motion().fine, me.motion().route_len), ((3203, 3200), (3203 * 128 + 64, 3200 * 128 + 64), 0));
    }

    #[test]
    fn nonsense_never_panics() {
        let Some(assets) = assets() else { return };
        let mut x = 0x9e37_79b9u32;
        let mut random = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let (mut packets, mut failures) = (0, 0);
        for round in 0..400 {
            let mut session = in_game(&assets, round % 4 == 0);
            let mut now = 0;
            for _ in 0..200 {
                let opcode = loop {
                    let opcode = random() as u8;
                    // Without an unknown opcode or a logout, a session gets much further.
                    if SIZES[opcode as usize] != 0 && opcode != crate::prot::server::LOGOUT {
                        break opcode;
                    }
                };
                let mut packet = vec![opcode];
                let size = match SIZES[opcode as usize] {
                    -1 => {
                        let n = random() as u8 % 60;
                        packet.push(n);
                        n as usize
                    }
                    -2 => {
                        let n = (random() % 300) as u16;
                        packet.extend(n.to_be_bytes());
                        n as usize
                    }
                    n => n as usize,
                };
                // Mostly small numbers, since those get past more checks.
                let small = random() % 3 > 0;
                packet.extend((0..size).map(|_| if small && random() % 4 > 0 { random() as u8 % 8 } else { random() as u8 }));
                now += random() as u64 % 700;
                session.receive(&packet, now);
                session.tick(now);
                if random() % 8 == 0 {
                    session.game.awaiting_players = false;
                    for file in session.load_scene() {
                        assets.add_map(file, None).unwrap();
                    }
                    session.walk_to(random() as i32 % 13000, random() as i32 % 13000, false);
                }
                // Carry on after an error, to test whatever state it left behind.
                failures += !session.is_in_game() as u32;
                session.status = Status::InGame;
            }
            packets += session.traffic.packets_in;
        }
        assert!(packets == 80_000 && failures > 0);
    }
}
