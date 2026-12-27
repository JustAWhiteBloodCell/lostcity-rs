//! Notices scripts that keep trying the same thing in vain.

use lc_client::Session;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// How often the same job has to fail in the same way, and for how long at least, as ore may take a
/// while to grow back.
const TIMES: u32 = 20;
const PATIENCE: Duration = Duration::from_secs(90);
/// Ways to fail that are kept apart.
const MOST: usize = 500;

pub struct Fuse {
    failures: HashMap<String, u32>,
    /// Experience and backpack. Any change of these means that the script gets somewhere.
    progress: (i64, Vec<(u16, i32)>),
    since: Instant,
    /// Why the script should stop.
    pub blown: Option<String>,
}

impl Default for Fuse {
    fn default() -> Self {
        Fuse { failures: HashMap::new(), progress: Default::default(), since: Instant::now(), blown: None }
    }
}

impl Fuse {
    /// A job of the script has failed.
    pub fn failed(&mut self, session: &Session, job: &str, why: &str) {
        let game = session.game();
        let backpack = game.ui.inventory(crate::native::BACKPACK).iter().flatten().map(|i| (i.id, i.count)).collect();
        let progress = (game.stats.iter().map(|s| s.xp as i64).sum(), backpack);
        if progress != self.progress {
            *self = Fuse { progress, ..Fuse::default() };
        }
        // Places and amounts do not make it another failure.
        let mut kind = format!("{job} ");
        for c in why.chars().take(200) {
            let c = if c.is_ascii_digit() { '#' } else { c };
            if c != '#' || !kind.ends_with('#') {
                kind.push(c);
            }
        }
        if self.failures.len() >= MOST && !self.failures.contains_key(&kind) {
            return;
        }
        let times = self.failures.entry(kind).or_default();
        *times += 1;
        if *times >= TIMES && self.since.elapsed() >= PATIENCE {
            let short: String = why.chars().take(200).collect();
            self.blown.get_or_insert(format!("{job} failed {times} times without getting anywhere: {short}"));
        }
    }
}
