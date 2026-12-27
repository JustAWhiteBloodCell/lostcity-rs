use crate::{Archive, CacheError, FileIndex, MapSource, Scene, config::Configs, interface::Interfaces, unpack_file};
use lc_io::JagFile;
use std::{
    any::Any,
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

/// The archives a session needs, plus the checksums it must present at login.
pub struct Archives {
    pub checksums: [i32; 9],
    pub config: Vec<u8>,
    pub interface: Vec<u8>,
    pub versionlist: Vec<u8>,
}

pub enum SceneLookup {
    Ready(Arc<Scene>),
    /// These map files must be given to [`Assets::add_map`] first.
    Missing(Vec<u16>),
}

type Things = HashMap<Box<[u8]>, Weak<dyn Any + Send + Sync>>;

/// Everything decoded from the game files. Share it with `Arc`.
pub struct Assets {
    pub checksums: [i32; 9],
    pub config: Configs,
    pub interfaces: Interfaces,
    pub index: FileIndex,
    /// Inflated map files. `None` marks one that the server does not have.
    maps: Mutex<HashMap<u16, Option<Arc<[u8]>>>>,
    /// Scenes that some session still uses.
    scenes: Mutex<HashMap<(i32, i32), Weak<Scene>>>,
    /// Anything else that sessions got from the server and can share, by its bytes.
    things: Mutex<Things>,
}

/// Both caches stay consistent between statements, so a panic elsewhere does not spoil them.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Assets {
    pub fn new(archives: Archives) -> Result<Self, CacheError> {
        Ok(Assets {
            checksums: archives.checksums,
            config: Configs::load(&JagFile::new(archives.config)?)?,
            interfaces: Interfaces::load(&JagFile::new(archives.interface)?)?,
            index: FileIndex::load(&JagFile::new(archives.versionlist)?)?,
            maps: Mutex::default(),
            scenes: Mutex::default(),
            things: Mutex::default(),
        })
    }

    /// Adds a map file as stored by the server, or records that there is none.
    pub fn add_map(&self, file: u16, stored: Option<&[u8]>) -> Result<(), CacheError> {
        let data = match stored {
            Some(s) => {
                let bad = CacheError::BadFile { archive: Archive::Map, file };
                if !self.index.verify(Archive::Map, file, s) {
                    return Err(bad);
                }
                Some(unpack_file(s).ok_or(bad)?.into())
            }
            None => None,
        };
        lock(&self.maps).insert(file, data);
        Ok(())
    }

    /// Decodes something, unless some session still has the same.
    pub fn share<T: Any + Send + Sync>(&self, data: &[u8], decode: impl FnOnce() -> Option<T>) -> Option<Arc<T>> {
        let mut things = lock(&self.things);
        if let Some(known) = things.get(data).and_then(Weak::upgrade).and_then(|t| t.downcast().ok()) {
            return Some(known);
        }
        let new = Arc::new(decode()?);
        if things.len() == things.capacity() {
            things.retain(|_, t| t.strong_count() > 0);
        }
        things.insert(data.into(), Arc::downgrade(&new) as Weak<dyn Any + Send + Sync>);
        Some(new)
    }

    /// The build area around a zone, shared with every other session that is there.
    pub fn scene(&self, centre_zone: (i32, i32)) -> SceneLookup {
        if let Some(scene) = lock(&self.scenes).get(&centre_zone).and_then(Weak::upgrade) {
            return SceneLookup::Ready(scene);
        }
        let mut missing = Vec::new();
        let sources = {
            let maps = lock(&self.maps);
            let mut get = |file: u16| match maps.get(&file) {
                Some(data) => data.clone(),
                None if !self.index.exists(Archive::Map, file) => None,
                None => {
                    missing.push(file);
                    None
                }
            };
            Scene::squares(centre_zone)
                .into_iter()
                .filter_map(|(x, z)| {
                    let files = self.index.map_square(x, z)?;
                    Some(MapSource { x, z, land: get(files.land), locs: get(files.locs) })
                })
                .collect()
        };
        if !missing.is_empty() {
            return SceneLookup::Missing(missing);
        }
        let scene = Arc::new(Scene::build(centre_zone, sources, &self.config.locs));
        let mut scenes = lock(&self.scenes);
        scenes.retain(|_, s| s.strong_count() > 0);
        scenes.insert(centre_zone, Arc::downgrade(&scene));
        SceneLookup::Ready(scene)
    }
}
