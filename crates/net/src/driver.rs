use crate::{Files, OnDemand, World};
use lc_cache::{Archive, Assets};
use lc_client::{Credentials, Failure, LoginError, Options, Session, Status};
use mio::{Events, Interest, Poll, Token, Waker, net::TcpStream};
use std::{
    collections::HashSet,
    io::{self, ErrorKind, Read, Write},
    net::{SocketAddr, ToSocketAddrs},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(pub usize);

/// What the driver does about lost connections and temporary refusals.
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// Attempts in a row before giving up; 0 to never try again.
    pub retries: u32,
    /// Wait before the first retry. It doubles each time, up to 30 seconds.
    pub delay: Duration,
    /// Silence from the server after which the connection counts as lost.
    pub timeout: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { retries: 6, delay: Duration::from_secs(2), timeout: Duration::from_secs(15) }
    }
}

/// State of a session's connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Connected,
    Waiting,
    /// Over for good, for this reason. The session's own status can tell more.
    Closed(String),
}

struct Connection {
    session: Session,
    socket: Option<TcpStream>,
    link: Link,
    /// Whether a write is waiting for the socket to drain.
    blocked: bool,
    last_heard: u64,
    failures: u32,
    retry_at: u64,
    /// Whether it is already in the list of sessions to look at.
    queued: bool,
    /// Whether to give up at the first refusal, which ends with the first login.
    once: bool,
}

const LOADER: Token = Token(usize::MAX);
const SWEEP_MS: u64 = 200;

type MapFile = (u16, Option<Vec<u8>>);

/// Runs sessions against one world. Call [`Driver::turn`] in a loop, and act on the sessions it returns.
pub struct Driver {
    world: SocketAddr,
    /// Where files come from.
    source: (World, Files),
    assets: Arc<Assets>,
    policy: Policy,
    poll: Poll,
    events: Events,
    connections: Vec<Option<Connection>>,
    free: Vec<usize>,
    /// Sessions that something happened to.
    active: Vec<usize>,
    animated: bool,
    /// How long to let things pile up between looks at the network, and the last look.
    gather: Duration,
    looked: Instant,
    started: Instant,
    last_sweep: u64,
    buffer: Box<[u8]>,
    wanted: Sender<u16>,
    loaded: Receiver<MapFile>,
    loading: HashSet<u16>,
}

impl Driver {
    pub fn new(world: &World, assets: Arc<Assets>, files: Files, policy: Policy) -> io::Result<Self> {
        let poll = Poll::new()?;
        let waker = Waker::new(poll.registry(), LOADER)?;
        let address = (world.host.as_str(), world.game_port).to_socket_addrs()?.next().ok_or(ErrorKind::AddrNotAvailable)?;
        let (wanted, requests) = channel();
        let (done, loaded) = channel();
        let (index, service) = (assets.clone(), OnDemand::new(world.clone(), files.clone()));
        let source = (world.clone(), files);
        // Ends when the driver, and with it the sender of requests, is dropped.
        thread::Builder::new().name("map loader".into()).spawn(move || load_maps(&index, service, requests, done, waker))?;
        Ok(Driver {
            world: address,
            source,
            assets,
            policy,
            poll,
            events: Events::with_capacity(1024),
            connections: Vec::new(),
            free: Vec::new(),
            active: Vec::new(),
            animated: false,
            gather: Duration::ZERO,
            looked: Instant::now(),
            started: Instant::now(),
            last_sweep: 0,
            buffer: vec![0; 64 * 1024].into(),
            wanted,
            loaded,
            loading: HashSet::new(),
        })
    }

    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn assets(&self) -> &Arc<Assets> {
        &self.assets
    }

    /// Starts a session. Its login happens in the turns that follow.
    pub fn add(&mut self, credentials: Credentials, options: Options) -> SessionId {
        self.start(credentials, options, false)
    }

    /// Like [`Driver::add`], but for someone who waits for the answer: closes as soon as the server
    /// refuses or cannot be reached. Once in the game, lost connections are mended as usual.
    pub fn login(&mut self, credentials: Credentials, options: Options) -> SessionId {
        self.start(credentials, options, true)
    }

    fn start(&mut self, credentials: Credentials, options: Options, once: bool) -> SessionId {
        self.animated |= options.animate;
        let now = self.now();
        let connection = Connection {
            session: Session::new(self.assets.clone(), credentials, options),
            socket: None,
            link: Link::Waiting,
            blocked: false,
            last_heard: now,
            failures: 0,
            retry_at: now,
            queued: false,
            once,
        };
        let id = self.free.pop().unwrap_or(self.connections.len());
        if id == self.connections.len() {
            self.connections.push(None);
        }
        self.connections[id] = Some(connection);
        self.open(id);
        SessionId(id)
    }

    /// Starts or stops animating a session, which drawing it needs.
    pub fn animate(&mut self, id: SessionId, on: bool) {
        if let Some(Some(c)) = self.connections.get_mut(id.0) {
            c.session.set_animated(on);
        }
        self.animated = self.connections.iter().flatten().any(|c| c.session.is_animated());
    }

    /// Lets things pile up for this long between looks at the network. Handling them together takes
    /// far less than waking up for each, at the price of hearing of them later.
    pub fn gather(&mut self, time: Duration) {
        self.gather = time;
    }

    /// Drops a session and its connection, without logging out.
    pub fn remove(&mut self, id: SessionId) -> Option<Session> {
        let connection = self.connections.get_mut(id.0)?.take()?;
        self.active.retain(|&i| i != id.0);
        self.free.push(id.0);
        Some(connection.session)
    }

    pub fn session(&self, id: SessionId) -> Option<&Session> {
        Some(&self.connections.get(id.0)?.as_ref()?.session)
    }

    /// For acting on a session. What it writes is sent in the next turn.
    pub fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.queue(id.0);
        Some(&mut self.connections.get_mut(id.0)?.as_mut()?.session)
    }

    /// Cuts the connection as if the network had failed, to exercise recovery.
    pub fn disconnect(&mut self, id: SessionId) {
        self.lost(id.0, "disconnected");
    }

    pub fn link(&self, id: SessionId) -> Option<&Link> {
        Some(&self.connections.get(id.0)?.as_ref()?.link)
    }

    pub fn ids(&self) -> impl Iterator<Item = SessionId> {
        self.connections.iter().enumerate().filter(|(_, c)| c.is_some()).map(|(i, _)| SessionId(i))
    }

    fn queue(&mut self, id: usize) {
        if let Some(Some(c)) = self.connections.get_mut(id)
            && !c.queued
        {
            c.queued = true;
            self.active.push(id);
        }
    }

    /// Sends what sessions wrote, waits up to `timeout` for something to happen, and returns the
    /// sessions it happened to. Drain their events, or they pile up.
    pub fn turn(&mut self, timeout: Duration) -> io::Result<Vec<SessionId>> {
        for id in std::mem::take(&mut self.active) {
            if let Some(Some(c)) = self.connections.get_mut(id) {
                c.queued = false;
            }
            self.flush(id);
        }
        let limit = Duration::from_millis(if self.animated { lc_client::CYCLE_MS } else { SWEEP_MS });
        if let Some(rest) = self.gather.checked_sub(self.looked.elapsed()).filter(|r| !r.is_zero()) {
            thread::sleep(rest);
        }
        let mut events = std::mem::replace(&mut self.events, Events::with_capacity(0));
        match self.poll.poll(&mut events, Some(timeout.min(limit))) {
            Err(e) if e.kind() != ErrorKind::Interrupted => return Err(e),
            _ => {}
        }
        self.looked = Instant::now();
        for event in &events {
            if event.token() == LOADER {
                self.take_maps();
                continue;
            }
            let id = event.token().0;
            if event.is_readable() || event.is_read_closed() || event.is_error() {
                self.read(id);
            }
            if event.is_writable() {
                if let Some(Some(c)) = self.connections.get_mut(id) {
                    c.blocked = false;
                }
                self.flush(id);
            }
        }
        self.events = events;
        self.sweep();
        Ok(self.active.iter().map(|&i| SessionId(i)).collect())
    }

    /// Timed work: keeping connections alive, giving up on silent ones, and retrying.
    fn sweep(&mut self) {
        let now = self.now();
        let full = now - self.last_sweep >= SWEEP_MS;
        if !full && !self.animated {
            return;
        }
        if full {
            self.last_sweep = now;
            if self.assets.takes_world() {
                let (assets, (world, files)) = (self.assets.clone(), self.source.clone());
                let started = thread::Builder::new().name("world map".into()).spawn(move || load_world(&assets, OnDemand::new(world, files)));
                if started.is_err() {
                    self.assets.build_world(None);
                }
            }
        }
        for id in 0..self.connections.len() {
            let Some(c) = &mut self.connections[id] else { continue };
            if !full && !c.session.is_animated() {
                continue;
            }
            if c.socket.is_some() {
                c.session.tick(now);
                if now.saturating_sub(c.last_heard) > self.policy.timeout.as_millis() as u64 {
                    self.lost(id, "timed out");
                } else {
                    self.flush(id);
                }
            } else if c.link == Link::Waiting && now >= c.retry_at {
                self.open(id);
            }
        }
    }

    fn open(&mut self, id: usize) {
        let now = self.now();
        let Some(Some(c)) = self.connections.get_mut(id) else { return };
        let result = TcpStream::connect(self.world).and_then(|mut socket| {
            self.poll.registry().register(&mut socket, Token(id), Interest::READABLE | Interest::WRITABLE)?;
            Ok(socket)
        });
        match result {
            Ok(socket) => {
                c.socket = Some(socket);
                c.link = Link::Connected;
                // Wait for the event that says it is connected.
                c.blocked = true;
                c.last_heard = now;
            }
            Err(e) => self.lost(id, &e.to_string()),
        }
    }

    fn flush(&mut self, id: usize) {
        let Some(Some(c)) = self.connections.get_mut(id) else { return };
        let (Some(socket), false) = (&mut c.socket, c.blocked) else { return };
        let out = c.session.output();
        let mut sent = 0;
        let mut error = None;
        while sent < out.len() {
            match socket.write(&out[sent..]) {
                Ok(n) => sent += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    c.blocked = true;
                    break;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        out.drain(..sent);
        if let Some(e) = error {
            self.lost(id, &e.to_string());
        }
    }

    fn read(&mut self, id: usize) {
        let now = self.now();
        let Some(Some(c)) = self.connections.get_mut(id) else { return };
        let mut lost = None;
        while let Some(socket) = &mut c.socket {
            match socket.read(&mut self.buffer) {
                Ok(0) => lost = Some("closed by the server".to_owned()),
                Ok(n) => {
                    c.last_heard = now;
                    c.session.receive(&self.buffer[..n], now);
                    if n == self.buffer.len() {
                        continue;
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => lost = Some(e.to_string()),
            }
            break;
        }
        match c.session.status() {
            Status::LoggingIn => {}
            Status::InGame => (c.failures, c.once) = (0, false),
            Status::LoggedOut => {
                c.socket = None;
                c.link = Link::Closed("logged out".into());
                lost = None;
            }
            Status::Failed(failure) => {
                let reason = failure.to_string();
                let temporary = matches!(failure, Failure::Login(e) if e.is_temporary());
                c.socket = None;
                if !temporary {
                    c.link = Link::Closed(reason);
                    lost = None;
                } else {
                    lost = Some(reason);
                }
            }
        }
        self.queue(id);
        match lost {
            Some(reason) => self.lost(id, &reason),
            None => self.load_scene(id),
        }
    }

    fn lost(&mut self, id: usize, reason: &str) {
        let now = self.now();
        let Some(Some(c)) = self.connections.get_mut(id) else { return };
        c.socket = None;
        c.failures += 1;
        // This answer only means to ask again.
        let asked = matches!(c.session.status(), Status::Failed(Failure::Login(LoginError(1))));
        if c.failures > if c.once && !asked { 0 } else { self.policy.retries } {
            c.link = Link::Closed(reason.to_owned());
        } else {
            let wait = self.policy.delay * (1 << (c.failures - 1).min(4));
            c.retry_at = now + wait.min(Duration::from_secs(30)).as_millis() as u64;
            c.link = Link::Waiting;
            c.session.reconnect();
        }
        self.queue(id);
    }

    fn load_scene(&mut self, id: usize) {
        let Some(Some(c)) = self.connections.get_mut(id) else { return };
        for file in c.session.load_scene() {
            if self.loading.insert(file) {
                // Fails only if the loader died, in which case the scene never becomes ready.
                let _ = self.wanted.send(file);
            }
        }
    }

    fn take_maps(&mut self) {
        while let Ok((file, stored)) = self.loaded.try_recv() {
            self.loading.remove(&file);
            // A file that does not unpack counts as missing, like one the server does not have.
            if self.assets.add_map(file, stored.as_deref()).is_err() {
                let _ = self.assets.add_map(file, None);
            }
        }
        for id in 0..self.connections.len() {
            if self.connections[id].as_ref().is_some_and(|c| c.session.is_in_game() && c.session.game().scene.is_none()) {
                self.load_scene(id);
                self.queue(id);
            }
        }
    }
}

/// Gets every map file and makes the map of the world.
fn load_world(assets: &Assets, mut service: OnDemand) {
    let files = assets.index.map_squares().iter().flat_map(|(_, f)| [f.land, f.locs]).filter(|&f| assets.index.exists(Archive::Map, f));
    let (list, mut stored) = (files.map(|f| (Archive::Map, f)).collect::<Vec<_>>(), Vec::new());
    for _ in 0..5 {
        stored.clear();
        if service.fetch(&assets.index, &list, |_, file, data| stored.extend(data.map(|d| (file, d)))).is_ok() {
            return assets.build_world(Some(stored));
        }
        thread::sleep(Duration::from_secs(2));
    }
    assets.build_world(None);
}

fn load_maps(assets: &Assets, mut service: OnDemand, requests: Receiver<u16>, done: Sender<MapFile>, waker: Waker) {
    while let Ok(first) = requests.recv() {
        let mut wanted: HashSet<u16> = requests.try_iter().chain([first]).collect();
        // Keep trying: sessions stand still until their surroundings are there.
        while !wanted.is_empty() {
            let list: Vec<_> = wanted.iter().map(|&f| (Archive::Map, f)).collect();
            let result = service.fetch(&assets.index, &list, |_, file, data| {
                wanted.remove(&file);
                let _ = done.send((file, data));
            });
            if waker.wake().is_err() {
                return;
            }
            if result.is_err() {
                thread::sleep(Duration::from_secs(1));
            }
        }
    }
}
