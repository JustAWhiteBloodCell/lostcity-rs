//! The folder of the original server, whose files this one works with.

use crate::{
    config::Config,
    script::Scripts,
    store::FileStore,
    types::{Error, Paths, Types},
    world::World,
};
use lc_cache::words::WordFilter;
use lc_io::JagFile;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Everything that building the content makes.
pub struct Content {
    pub files: Arc<FileStore>,
    pub types: Arc<Types>,
    pub scripts: Arc<Scripts>,
}

pub struct Home {
    /// Engine-TS.
    pub engine: PathBuf,
    pub paths: Paths,
}

impl Home {
    /// The content is expected next to the engine, in `content`, like the original does.
    pub fn new(engine: &Path, content: Option<PathBuf>) -> Self {
        let content = content.unwrap_or_else(|| engine.join("../content"));
        Home { engine: engine.into(), paths: Paths { pack: engine.join("data/pack"), content } }
    }
    pub fn config(&self) -> Result<Config, Error> {
        Config::load(&self.engine.join("data/config/world.json"))
    }
    pub fn content(&self, config: &Config) -> Result<Content, Error> {
        let files = Arc::new(FileStore::open(&self.paths.pack)?);
        let types = Types::load(&self.paths, &files, config.members)?;
        let scripts = Scripts::load(&self.paths.pack.join("server"))?;
        Ok(Content { files, types: Arc::new(types), scripts: Arc::new(scripts) })
    }
    pub fn words(&self) -> Result<WordFilter, Error> {
        let path = self.engine.join("data/raw/wordenc");
        let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(WordFilter::load(&JagFile::new(data)?)?)
    }
    pub fn world(&self, config: Arc<Config>, content: &Content) -> Result<World, Error> {
        let (ground, spawns) = crate::map::load(&content.types, &self.paths)?;
        Ok(World::new(content.types.clone(), content.scripts.clone(), Arc::new(self.words()?), config, ground, &spawns))
    }
}
