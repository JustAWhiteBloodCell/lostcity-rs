//! Saves of characters, in the folder of the original server.

use crate::Result;
use lc_server::save::Character;
use std::{io::ErrorKind, path::{Path, PathBuf}};
use tokio::fs;

pub struct Saves {
    folder: PathBuf,
}

impl Saves {
    pub fn new(engine: &Path) -> Self {
        Saves { folder: engine.join("data/players") }
    }
    pub async fn read(&self, profile: &str, name: &str) -> Result<Option<Vec<u8>>> {
        match fs::read(self.folder.join(profile).join(format!("{name}.sav"))).await {
            Ok(save) => Ok(Some(save)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("could not read the save of {name}: {e}").into()),
        }
    }
    /// Replaces the whole save or nothing, whatever happens in between.
    pub async fn write(&self, profile: &str, name: &str, save: &[u8]) -> Result {
        let folder = self.folder.join(profile);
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
        let file = self.folder.join(profile).join(format!("{name}.sav.rejected"));
        fs::create_dir_all(self.folder.join(profile)).await?;
        fs::write(&file, save).await?;
        eprintln!("A save of {name} {problem}. It is kept in {}", file.display());
        Ok(false)
    }
}
