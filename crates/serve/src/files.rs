//! Saves of characters, in the folder of the original server, or only in memory.

use crate::Result;
use lc_server::save::Character;
use std::{collections::HashMap, io::ErrorKind, path::{Path, PathBuf}, sync::{Mutex, PoisonError}};
use tokio::fs;

pub enum Saves {
    Folder(PathBuf),
    /// By profile and name, for as long as the process runs.
    Memory(Mutex<HashMap<(String, String), Vec<u8>>>),
}

impl Saves {
    pub fn new(engine: &Path) -> Self {
        Saves::Folder(engine.join("data/players"))
    }
    pub fn in_memory() -> Self {
        Saves::Memory(Mutex::default())
    }
    pub async fn read(&self, profile: &str, name: &str) -> Result<Option<Vec<u8>>> {
        let folder = match self {
            Saves::Folder(folder) => folder,
            Saves::Memory(saves) => return Ok(saves.lock().unwrap_or_else(PoisonError::into_inner).get(&(profile.into(), name.into())).cloned()),
        };
        match fs::read(folder.join(profile).join(format!("{name}.sav"))).await {
            Ok(save) => Ok(Some(save)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("could not read the save of {name}: {e}").into()),
        }
    }
    /// Replaces the whole save or nothing, whatever happens in between.
    pub async fn write(&self, profile: &str, name: &str, save: &[u8]) -> Result {
        let folder = match self {
            Saves::Folder(folder) => folder.join(profile),
            Saves::Memory(saves) => {
                saves.lock().unwrap_or_else(PoisonError::into_inner).insert((profile.into(), name.into()), save.into());
                return Ok(());
            }
        };
        fs::create_dir_all(&folder).await?;
        let (new, file) = (folder.join(format!("{name}.sav.new")), folder.join(format!("{name}.sav")));
        let write = async {
            use tokio::io::AsyncWriteExt;
            let mut out = fs::File::create(&new).await?;
            out.write_all(save).await?;
            out.sync_all().await?;
            fs::rename(&new, &file).await
        };
        write.await.map_err(|e| format!("could not write the save of {name}: {e}").into())
    }
    /// Keeps a save next to the others, for somebody to look at.
    async fn put_aside(&self, profile: &str, name: &str, why: &str, save: &[u8]) -> Result<Option<PathBuf>> {
        let Saves::Folder(folder) = self else { return Ok(None) };
        let folder = folder.join(profile);
        fs::create_dir_all(&folder).await?;
        let file = folder.join(format!("{name}.sav.{why}"));
        fs::write(&file, save).await?;
        Ok(Some(file))
    }
    /// For a save that the login server did not take.
    pub async fn rescue(&self, profile: &str, name: &str, save: &[u8]) {
        match self.put_aside(profile, name, "unsent", save).await {
            Ok(Some(file)) => eprintln!("The save of {name} could not be delivered. It is kept in {}", file.display()),
            Ok(None) => {}
            Err(e) => eprintln!("The save of {name} is lost: {e}"),
        }
    }
    /// The same, unless that would lose something. Then the save is kept apart, and this tells false.
    pub async fn write_checked(&self, profile: &str, name: &str, save: &[u8]) -> Result<bool> {
        let problem = if !Character::verify(save) {
            "is damaged"
        } else if let Some(old) = self.read(profile, name).await?
            && Character::verify(&old)
            && Character::progress(&old).0 > Character::progress(save).0
        {
            "is older than the one that is there"
        } else {
            self.write(profile, name, save).await?;
            return Ok(true);
        };
        match self.put_aside(profile, name, "rejected", save).await? {
            Some(file) => eprintln!("A save of {name} {problem}. It is kept in {}", file.display()),
            None => eprintln!("A save of {name} {problem}, and is not kept"),
        }
        Ok(false)
    }
}
