//! The two kinds of file that packs come in.

use crate::types::Error;
use std::{
    collections::HashMap,
    io::Read,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

pub fn gunzip(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() * 4);
    flate2::read::GzDecoder::new(data).read_to_end(&mut out).ok()?;
    Some(out)
}

type Files = HashMap<(usize, usize), Option<Arc<[u8]>>>;

/// `main_file_cache`: what clients download, in sectors of 520 bytes.
pub struct FileStore {
    data: Vec<u8>,
    index: Vec<Vec<u8>>,
    joined: Mutex<Files>,
}

impl FileStore {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| format!("{}: {e}", dir.join(name).display()));
        Ok(FileStore {
            data: read("main_file_cache.dat")?,
            index: (0..5).map(|i| read(&format!("main_file_cache.idx{i}"))).collect::<Result<_, _>>()?,
            joined: Mutex::default(),
        })
    }

    pub fn count(&self, archive: usize) -> usize {
        self.index.get(archive).map_or(0, |i| i.len() / 6)
    }

    pub fn read(&self, archive: usize, file: usize) -> Option<Arc<[u8]>> {
        let mut joined = self.joined.lock().unwrap_or_else(PoisonError::into_inner);
        joined.entry((archive, file)).or_insert_with(|| self.join(archive, file).map(Arc::from)).clone()
    }

    fn join(&self, archive: usize, file: usize) -> Option<Vec<u8>> {
        let g3 = |b: &[u8]| (b[0] as usize) << 16 | (b[1] as usize) << 8 | b[2] as usize;
        let entry = self.index.get(archive)?.get(file * 6..file * 6 + 6)?;
        let (size, mut sector) = (g3(entry), g3(&entry[3..]));
        if sector == 0 {
            return None;
        }
        let mut out = Vec::with_capacity(size);
        for part in 0.. {
            if out.len() >= size {
                break;
            }
            let head = self.data.get(sector * 520..sector * 520 + 8)?;
            let same = u16::from_be_bytes([head[0], head[1]]) as usize == file
                && u16::from_be_bytes([head[2], head[3]]) as usize == part
                && head[7] as usize == archive + 1;
            if sector == 0 || !same {
                return None;
            }
            let start = sector * 520 + 8;
            out.extend(self.data.get(start..start + (size - out.len()).min(512))?);
            sector = g3(&head[4..]);
        }
        Some(out)
    }
}

/// A log of named blobs, where the last one with a name counts.
pub struct BlobStore {
    data: Vec<u8>,
    index: HashMap<String, (usize, usize)>,
    order: Vec<String>,
}

impl BlobStore {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut store = BlobStore { data, index: HashMap::new(), order: Vec::new() };
        let mut at = 0;
        while let Some(head) = store.data.get(at..at + 7) {
            let name = at + 7;
            let value = name + u16::from_be_bytes([head[1], head[2]]) as usize;
            let len = u32::from_be_bytes([head[3], head[4], head[5], head[6]]) as usize;
            if !matches!(head[0], 1 | 2) || value + len > store.data.len() {
                break;
            }
            let key = String::from_utf8_lossy(&store.data[name..value]).into_owned();
            if head[0] == 2 {
                store.index.remove(&key);
                store.order.retain(|k| *k != key);
            } else if store.index.insert(key.clone(), (value, len)).is_none() {
                store.order.push(key);
            }
            at = value + len;
        }
        Ok(store)
    }

    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.index.get(key).map(|&(at, len)| &self.data[at..at + len])
    }

    /// The names that start with `prefix`, oldest first.
    pub fn keys<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> {
        self.order.iter().map(String::as_str).filter(move |k| k.starts_with(prefix))
    }
}
