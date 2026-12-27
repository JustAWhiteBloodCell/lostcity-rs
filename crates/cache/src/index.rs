use crate::CacheError;
use lc_io::{JagFile, Reader, crc32};
use std::io::Read;

/// On-demand archives, numbered as on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Archive {
    Model = 0,
    Anim = 1,
    Midi = 2,
    Map = 3,
}

impl Archive {
    pub const ALL: [Archive; 4] = [Archive::Model, Archive::Anim, Archive::Midi, Archive::Map];
}

#[derive(Debug, Clone, Copy)]
pub struct MapSquareFiles {
    pub land: u16,
    pub locs: u16,
    /// Whether free players may enter.
    pub free: bool,
}

/// What the server has on demand, from the `versionlist` archive.
pub struct FileIndex {
    /// Version and checksum per archive and file.
    files: [Vec<(u16, i32)>; 4],
    /// Sorted by square id (`x << 8 | z`).
    maps: Vec<(u16, MapSquareFiles)>,
}

impl FileIndex {
    pub fn load(list: &JagFile) -> Result<Self, CacheError> {
        let table = |name: &str| -> Result<Vec<(u16, i32)>, CacheError> {
            let versions = list.read(&format!("{name}_version"))?;
            let crcs = list.read(&format!("{name}_crc"))?;
            let (mut v, mut c) = (Reader::new(&versions), Reader::new(&crcs));
            Ok((0..versions.len() / 2).map(|_| (v.g2() as u16, c.g4())).collect())
        };
        let data = list.read("map_index")?;
        let mut r = Reader::new(&data);
        let mut maps: Vec<_> = (0..data.len() / 7)
            .map(|_| (r.g2() as u16, MapSquareFiles { land: r.g2() as u16, locs: r.g2() as u16, free: r.g1() != 0 }))
            .collect();
        maps.sort_by_key(|m| m.0);
        Ok(FileIndex { files: [table("model")?, table("anim")?, table("midi")?, table("map")?], maps })
    }

    pub fn map_square(&self, x: i32, z: i32) -> Option<MapSquareFiles> {
        let id = u16::try_from((x << 8) + z).ok()?;
        self.maps.binary_search_by_key(&id, |m| m.0).ok().map(|i| self.maps[i].1)
    }

    pub fn map_squares(&self) -> &[(u16, MapSquareFiles)] {
        &self.maps
    }

    pub fn count(&self, archive: Archive) -> usize {
        self.files[archive as usize].len()
    }

    /// Whether the server has this file at all.
    pub fn exists(&self, archive: Archive, file: u16) -> bool {
        self.files[archive as usize].get(file as usize).is_some_and(|f| f.0 != 0)
    }

    pub fn checksum(&self, archive: Archive, file: u16) -> Option<i32> {
        self.files[archive as usize].get(file as usize).map(|f| f.1)
    }

    /// Checks a stored file (gzip plus version trailer) against the expected version and checksum.
    pub fn verify(&self, archive: Archive, file: u16, stored: &[u8]) -> bool {
        let Some(&(version, crc)) = self.files[archive as usize].get(file as usize) else { return false };
        let Some((body, trailer)) = stored.split_last_chunk::<2>() else { return false };
        u16::from_be_bytes(*trailer) == version && crc32(body) == crc
    }
}

/// Inflates a stored file, dropping its version trailer.
pub fn unpack_file(stored: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(stored.len() * 4);
    flate2::read::GzDecoder::new(stored.split_last_chunk::<2>()?.0).read_to_end(&mut out).ok()?;
    Some(out)
}
