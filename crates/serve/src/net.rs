//! What clients say before they are in the game: whether they want to play or need files, and who they are.

use crate::{
    Result,
    clerk::{Attempt, Clerk, Verdict},
    demand,
    key::Key,
    login,
    metrics::Metrics,
    random,
    runner::{Newcomer, ToWorld, answer, safe_name},
    uuid,
    wire::Wire,
};
use lc_io::{Reader, crc32};
use lc_server::{config::Config, store::FileStore};
use std::{
    collections::HashMap,
    hash::Hash,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError, RwLock, mpsc::Sender},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::oneshot, time::{sleep, timeout}};

/// Opcodes of the first message.
const START: u8 = 14;
const FILES: u8 = 15;
const LOGIN: u8 = 16;
const RECONNECT: u8 = 18;

/// How long somebody can take to say who they are.
const PATIENCE: Duration = Duration::from_secs(30);

/// How often somebody tried lately. Trying again starts the time anew.
struct Tries<K> {
    lasts: Duration,
    seen: Mutex<HashMap<K, (i32, Instant)>>,
}

impl<K: Hash + Eq> Tries<K> {
    fn new(seconds: u64) -> Self {
        Tries { lasts: Duration::from_secs(seconds), seen: Mutex::default() }
    }
    /// Whether this is one too many. A limit of 0 is none.
    fn again(&self, who: K, limit: i32) -> bool {
        if limit <= 0 {
            return false;
        }
        let now = Instant::now();
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.retain(|_, (_, last)| now.duration_since(*last) < self.lasts);
        let (count, last) = seen.entry(who).or_insert((0, now));
        (*count, *last) = (*count + 1, now);
        *count >= limit
    }
}

/// The archives that clients need before they can start, as the current content has them.
pub struct Archives {
    pub sums: [u32; 9],
    /// The checksums of all of them, as clients get and send them.
    pub table: Vec<u8>,
}

impl Archives {
    fn new(files: &FileStore) -> Self {
        let sums = std::array::from_fn(|i| files.read(0, i).map_or(0, |data| crc32(&data) as u32));
        let hash = sums.iter().fold(1234u32, |hash, &sum| (hash << 1).wrapping_add(sum));
        Archives { sums, table: sums.iter().chain([&hash]).flat_map(|s| s.to_be_bytes()).collect() }
    }
}

pub struct Net {
    pub config: Arc<Config>,
    pub files: RwLock<Arc<FileStore>>,
    pub archives: RwLock<Arc<Archives>>,
    pub metrics: Arc<Metrics>,
    key: Key,
    clerk: Mutex<Option<Arc<Clerk>>>,
    world: Sender<ToWorld>,
    addresses: Tries<String>,
    devices: Tries<(i32, String)>,
}

/// How a login ends if not in the game.
struct No(Vec<u8>);

impl From<u8> for No {
    fn from(answer: u8) -> Self {
        No(vec![answer])
    }
}

impl Net {
    pub fn new(config: Arc<Config>, files: Arc<FileStore>, key: Key, metrics: Arc<Metrics>, world: Sender<ToWorld>) -> Arc<Self> {
        let archives = RwLock::new(Arc::new(Archives::new(&files)));
        Arc::new(Net { config, files: RwLock::new(files), archives, metrics, key, clerk: Mutex::default(), world, addresses: Tries::new(60), devices: Tries::new(15) })
    }
    pub fn set_clerk(&self, clerk: Option<Arc<Clerk>>) {
        *self.clerk.lock().unwrap_or_else(PoisonError::into_inner) = clerk;
    }
    pub fn set_files(&self, files: &Arc<FileStore>) {
        *self.archives.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(Archives::new(files));
        *self.files.write().unwrap_or_else(PoisonError::into_inner) = files.clone();
    }
    pub fn archives(&self) -> Arc<Archives> {
        self.archives.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Talks to a client until it is in the game, gone, or has all its files.
    pub async fn welcome(self: Arc<Self>, wire: Wire) {
        let line = wire.line.clone();
        let known = timeout(PATIENCE, self.greet(&wire)).await;
        match known {
            Ok(Some(true)) => demand::serve(&wire, &self.files).await,
            Ok(Some(false)) => {}
            Ok(None) | Err(_) => line.close(),
        }
    }

    /// Whether this one wants files, or was handed to the world. Nothing for somebody who is sent away.
    async fn greet(&self, wire: &Wire) -> Option<bool> {
        let mut seed = None;
        loop {
            match wire.read(1).await?[0] {
                START => {
                    // This is where the client once told which of the login servers it wants.
                    wire.read(1).await?;
                    wire.line.send(&[0; 8]);
                    if self.config.production && self.addresses.again(wire.address.clone(), self.config.address_limit) {
                        wire.line.send(&[answer::TOO_MANY]);
                        return None;
                    }
                    let mut ours = random::<8>();
                    ours[0] = 0;
                    let half = |at: usize| u32::from_be_bytes([ours[at], ours[at + 1], ours[at + 2], ours[at + 3]]);
                    seed = Some([half(0), half(4)]);
                    wire.line.send(&[&[0][..], &ours].concat());
                }
                opcode @ (LOGIN | RECONNECT) => {
                    let size = wire.read(1).await?[0] as usize;
                    let data = wire.read(size).await?;
                    if let Err(No(answer)) = self.login(wire, seed.take(), opcode == RECONNECT, &data).await {
                        wire.line.send(&answer);
                        return None;
                    }
                    return Some(false);
                }
                FILES => {
                    wire.line.send(&[0; 8]);
                    return Some(true);
                }
                _ => return None,
            }
        }
    }

    async fn login(&self, wire: &Wire, ours: Option<[u32; 2]>, reconnecting: bool, data: &[u8]) -> std::result::Result<(), No> {
        let ours = ours.ok_or(answer::REJECTED)?;
        let mut r = Reader::new(data);
        let revision = match r.g1() {
            0xff => r.g2(),
            revision => revision,
        };
        let low_memory = r.g1() & 1 != 0;
        let sums: Vec<u8> = (0..36).map(|_| r.g1() as u8).collect();
        if revision != self.config.revision || sums != self.archives().table[..36] {
            return Err(answer::UPDATED.into());
        }
        let secret: Vec<u8> = (0..r.g1()).map(|_| r.g1() as u8).collect();
        if r.overrun() {
            return Err(answer::UPDATED.into());
        }
        let secret = self.key.decrypt(&secret);
        let mut r = Reader::new(&secret);
        let magic = r.g1();
        let seed: [u32; 4] = std::array::from_fn(|_| r.g4() as u32);
        if magic != 10 || seed[2..] != ours {
            return Err(answer::UPDATED.into());
        }
        let (uid, name, password) = (r.g4(), r.gstr(), r.gstr());
        if r.overrun() {
            return Err(answer::BAD_SESSION.into());
        }

        let config = &self.config;
        if config.production && self.devices.again((uid, wire.address.clone()), config.device_limit) {
            return Err(answer::TOO_MANY.into());
        }
        if !(1..=12).contains(&name.chars().count()) || !(1..=20).contains(&password.chars().count()) {
            return Err(answer::WRONG_PASSWORD.into());
        }
        let name = safe_name(&name).ok_or(answer::WRONG_PASSWORD)?;
        let (sender, status) = oneshot::channel();
        let _ = self.world.send(ToWorld::Ask { name: name.clone(), answer: sender });
        let status = status.await.map_err(|_| answer::OFFLINE)?;
        if status.players > config.max_players.max(0) as usize {
            return Err(answer::FULL.into());
        }
        if status.is_leaving {
            return Err(answer::ALREADY_IN.into());
        }

        let clerk = self.clerk.lock().unwrap_or_else(PoisonError::into_inner).clone().ok_or(answer::OFFLINE)?;
        self.metrics.attempt();
        let start = Instant::now();
        let session = uuid();
        let who = Attempt { name: &name, password: &password, uid, session: &session, address: &wire.address, reconnecting, is_here: reconnecting && status.is_here };
        let verdict = clerk.admit(who).await;
        self.metrics.login(start.elapsed());
        let (save, staff, members, messages, muted_until) = match verdict {
            Ok(Verdict::Yes { save, staff, members, messages, muted_until }) => (save, staff, members, messages, muted_until),
            Ok(Verdict::No(why, reply)) => {
                return Err(match why {
                    login::answer::WRONG_PASSWORD => answer::WRONG_PASSWORD,
                    login::answer::ALREADY_IN => answer::ALREADY_IN,
                    login::answer::BANNED => answer::BANNED,
                    6 => 9,
                    login::answer::REFUSED => answer::REJECTED,
                    login::answer::BUSY => answer::TOO_MANY,
                    login::answer::NOT_A_MEMBER => answer::MEMBERS_WORLD,
                    login::answer::HOPPING => {
                        // The client counts these seconds down.
                        let left = reply["remaining"].as_f64().unwrap_or(0.0) / 1000.0;
                        return Err(No(vec![answer::JUST_LEFT, left.clamp(0.0, 255.0) as u8]));
                    }
                    _ => answer::OFFLINE,
                }
                .into());
            }
            Err(e) => {
                eprintln!("{name} cannot log in: {e}");
                return Err(answer::OFFLINE.into());
            }
        };
        let new = Newcomer { name, save, session, address: wire.address.clone(), line: wire.line.clone(), seed, reconnecting, low_memory, staff, members, messages, muted_until };
        self.world.send(ToWorld::Join(Box::new(new))).map_err(|_| answer::OFFLINE.into())
    }
}

/// Takes in everybody who connects by TCP.
pub async fn listen(net: Arc<Net>, listener: TcpListener) -> Result {
    loop {
        match listener.accept().await {
            Ok((stream, address)) => {
                let wire = Wire::new(address_of(address));
                tokio::spawn(wire.clone().run_tcp(stream));
                tokio::spawn(net.clone().welcome(wire));
            }
            Err(e) => {
                eprintln!("Could not take in a client: {e}");
                sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

pub fn address_of(address: SocketAddr) -> String {
    address.ip().to_canonical().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries() {
        let tries = Tries::new(60);
        assert_eq!([tries.again("a", 3), tries.again("a", 3), tries.again("b", 3), tries.again("a", 3)], [false, false, false, true]);
        assert!(!tries.again("a", 0));
        let short = Tries::new(0);
        assert!(!short.again("a", 2) && !short.again("a", 2));
    }
}
