//! What drawing needs on top of what every session has.

use crate::Result;
use lc_cache::{Archive, Assets, unpack_file};
use lc_io::JagFile;
use lc_net::{Files, OnDemand, World, load_archive};
use lc_render::RenderAssets;
use lc_view::Art;
use std::sync::Arc;

/// One of the archives that only drawing needs.
pub fn archive(world: &World, files: &Files, checksums: &[i32; 9], name: &str) -> Result<JagFile> {
    Ok(JagFile::new(load_archive(world, files, checksums, name)?)?)
}

/// Loads pictures, fonts and animations. Models come later, when something asks for them. `progress`
/// hears what it is doing and how much of everything is done, in percent.
pub fn load(world: &World, files: &Files, assets: &Assets, mut progress: impl FnMut(&str, i32)) -> Result<(Arc<Art>, Arc<RenderAssets>)> {
    let index = &assets.index;
    let models = RenderAssets::new(index.count(Archive::Model));
    let anims: Vec<_> = (0..index.count(Archive::Anim)).map(|i| (Archive::Anim, i as u16)).collect();
    progress("Requesting animations", 65);
    let mut done = 0;
    OnDemand::new(world.clone(), files.clone()).fetch(index, &anims, |_, _, data| {
        done += 1;
        if done % 32 == 0 {
            progress(&format!("Loading animations - {}%", done * 100 / anims.len()), 65);
        }
        if let Some(data) = data.and_then(|d| unpack_file(&d)) {
            models.add_anims(&data);
        }
    })?;
    assets.config.set_frame_delays(models.frame_delays());
    progress("Unpacking media", 80);
    let jag = |name| archive(world, files, &assets.checksums, name);
    let art = Art::load(&jag("title")?, &jag("media")?, &jag("textures")?, &assets.interfaces)?;
    Ok((Arc::new(art), Arc::new(models)))
}
