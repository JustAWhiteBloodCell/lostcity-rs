//! Game data that never changes while running. It is decoded once and shared by every session.

mod assets;
pub mod collision;
pub mod config;
mod index;
pub mod interface;
mod scene;
pub mod words;
mod world;

pub use assets::{Archives, Assets, SceneLookup};
pub use collision::{CollisionMap, Ground, SIZE, Steps, Variants};
pub use index::{Archive, FileIndex, MapSquareFiles, unpack_file};
pub use scene::{Layer, Loc, MapSource, Scene};
pub use words::WordFilter;
pub use world::{Route, Tile, WorldMap, beyond_wall, is_door, opens};

/// Why game data could not be decoded.
#[derive(Debug)]
pub enum CacheError {
    Archive(lc_io::JagError),
    /// A config record used an opcode this revision does not have.
    UnknownCode { file: &'static str, id: usize, code: i32 },
    Truncated(&'static str),
    BadFile { archive: Archive, file: u16 },
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            CacheError::Archive(e) => e.fmt(f),
            CacheError::UnknownCode { file, id, code } => write!(f, "{file}: record {id} has unknown opcode {code}"),
            CacheError::Truncated(file) => write!(f, "{file} is truncated"),
            CacheError::BadFile { archive, file } => write!(f, "{archive:?} file {file} failed its checksum"),
        }
    }
}
impl std::error::Error for CacheError {}
impl From<lc_io::JagError> for CacheError {
    fn from(e: lc_io::JagError) -> Self {
        CacheError::Archive(e)
    }
}
