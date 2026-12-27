use crate::{Bzip2Error, Reader, bunzip2};
use std::fmt;

#[derive(Debug)]
pub enum JagError {
    Truncated,
    Missing(String),
    Bzip2(Bzip2Error),
}

impl fmt::Display for JagError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            JagError::Truncated => write!(f, "archive is truncated"),
            JagError::Missing(name) => write!(f, "archive has no file {name:?}"),
            JagError::Bzip2(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for JagError {}
impl From<Bzip2Error> for JagError {
    fn from(e: Bzip2Error) -> Self {
        JagError::Bzip2(e)
    }
}

pub fn name_hash(name: &str) -> i32 {
    name.bytes().fold(0i32, |h, b| h.wrapping_mul(61).wrapping_add(b.to_ascii_uppercase() as i32 - 32))
}

struct Entry {
    hash: i32,
    unpacked: usize,
    packed: usize,
    offset: usize,
}

/// A named-file archive (`config`, `interface`, `media`, ...).
pub struct JagFile {
    data: Vec<u8>,
    /// Whether the archive was compressed as a whole, rather than file by file.
    whole: bool,
    entries: Vec<Entry>,
}

impl JagFile {
    pub fn new(src: Vec<u8>) -> Result<Self, JagError> {
        let mut r = Reader::new(&src);
        let (unpacked, packed) = (r.g3() as usize, r.g3() as usize);
        let whole = unpacked != packed;
        let (data, start) = if whole { (bunzip2(&src[r.pos..], unpacked)?, 0) } else { (src, 6) };

        let mut r = Reader::new(&data);
        r.pos = start;
        let count = r.g2() as usize;
        let mut offset = r.pos + count * 10;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let entry = Entry { hash: r.g4(), unpacked: r.g3() as usize, packed: r.g3() as usize, offset };
            offset += entry.packed;
            entries.push(entry);
        }
        if r.overrun() || offset > data.len() {
            return Err(JagError::Truncated);
        }
        Ok(JagFile { data, whole, entries })
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>, JagError> {
        let hash = name_hash(name);
        let e = self.entries.iter().find(|e| e.hash == hash).ok_or_else(|| JagError::Missing(name.into()))?;
        if self.whole {
            self.data.get(e.offset..e.offset + e.unpacked).map(<[u8]>::to_vec).ok_or(JagError::Truncated)
        } else {
            Ok(bunzip2(&self.data[e.offset..e.offset + e.packed], e.unpacked)?)
        }
    }
}
