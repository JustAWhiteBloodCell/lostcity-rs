//! Sends the files of the cache that clients ask for while they play.

use crate::wire::Wire;
use lc_server::store::FileStore;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, PoisonError, RwLock},
};

const MAX_PENDING: usize = 2048;
/// How much is sent before looking at what else they asked for.
const SLICE: usize = 8000;
const PART: usize = 500;
const KEEP_ALIVE: u8 = 10;

type Id = (u8, u16);

/// What a client still wants, the most urgent first.
#[derive(Default)]
struct Wanted {
    queues: [VecDeque<Id>; 3],
    urgency: HashMap<Id, u8>,
}

impl Wanted {
    /// False if that is more than anybody should want.
    fn add(&mut self, id: Id, urgency: u8) -> bool {
        match self.urgency.get(&id) {
            Some(&old) if old >= urgency => return true,
            None if self.urgency.len() >= MAX_PENDING => return false,
            _ => {}
        }
        self.urgency.insert(id, urgency);
        self.queues[urgency as usize].push_back(id);
        true
    }
    fn next(&mut self) -> Option<Id> {
        for urgency in (0..3).rev() {
            while let Some(id) = self.queues[urgency].pop_front() {
                // It may have become more urgent, and been sent, since.
                if self.urgency.get(&id) == Some(&(urgency as u8)) {
                    self.urgency.remove(&id);
                    return Some(id);
                }
            }
        }
        None
    }
}

/// A part of a file, with what tells clients which one.
fn part(id: Id, size: usize, part: usize, data: &[u8]) -> Vec<u8> {
    let mut out = vec![id.0, (id.1 >> 8) as u8, id.1 as u8, (size >> 8) as u8, size as u8, part as u8];
    out.extend(data);
    out
}

pub async fn serve(wire: &Wire, files: &RwLock<Arc<FileStore>>) {
    let mut wanted = Wanted::default();
    // The file that is on its way, and how much of it is.
    let mut sending: Option<(Id, Arc<[u8]>, usize)> = None;
    loop {
        while let Some(request) = wire.line.take(4) {
            let (id, urgency) = ((request[0], u16::from_be_bytes([request[1], request[2]])), request[3]);
            if urgency == KEEP_ALIVE || sending.as_ref().is_some_and(|s| s.0 == id) {
                continue;
            }
            if id.0 > 3 || urgency > 2 || !wanted.add(id, urgency) {
                return wire.line.close();
            }
        }
        let mut out = Vec::new();
        while out.len() < SLICE {
            if sending.is_none() {
                let Some(id) = wanted.next() else { break };
                let store = files.read().unwrap_or_else(PoisonError::into_inner).clone();
                let Some(data) = store.read(id.0 as usize + 1, id.1 as usize).filter(|d| !d.is_empty()) else {
                    out.extend(part(id, 0, 0, &[]));
                    continue;
                };
                sending = Some((id, data, 0));
            }
            if let Some((id, data, at)) = &mut sending {
                let end = data.len().min(*at + PART);
                out.extend(part(*id, data.len(), *at / PART, &data[*at..end]));
                *at = end;
                if end == data.len() {
                    sending = None;
                }
            }
        }
        // What was sent has to be taken before there is more.
        wire.line.send(&out);
        if wire.line.is_closed() {
            return;
        }
        wire.moved().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgent_first() {
        let mut wanted = Wanted::default();
        assert!(wanted.add((0, 1), 0) && wanted.add((0, 2), 1) && wanted.add((0, 1), 2) && wanted.add((0, 3), 0) && wanted.add((0, 1), 1));
        assert_eq!(std::iter::from_fn(|| wanted.next()).collect::<Vec<_>>(), [(0, 1), (0, 2), (0, 3)]);
        assert!((0..MAX_PENDING as u16).all(|f| wanted.add((1, f), 0)) && !wanted.add((2, 0), 0));
        assert_eq!(part((1, 0x102), 700, 1, &[9]), [1, 1, 2, 2, 188, 1, 9]);
    }
}
