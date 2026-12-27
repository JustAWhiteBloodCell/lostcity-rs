//! What drawing needs on top of what every session has.

use crate::Result;
use lc_cache::{Archive, Assets, unpack_file};
use lc_io::JagFile;
use lc_net::{Files, OnDemand, World, load_archive};
use lc_render::RenderAssets;
use lc_view::Art;
use std::sync::Arc;

/// Loads pictures, fonts and animations. Models come later, when something asks for them.
pub fn load(world: &World, files: &Files, assets: &Assets) -> Result<(Arc<Art>, Arc<RenderAssets>)> {
    let jag = |name| -> Result<JagFile> { Ok(JagFile::new(load_archive(world, files, assets, name)?)?) };
    let art = Art::load(&jag("title")?, &jag("media")?, &jag("textures")?, &assets.interfaces)?;
    let index = &assets.index;
    let models = RenderAssets::new(index.count(Archive::Model));
    let anims: Vec<_> = (0..index.count(Archive::Anim)).map(|i| (Archive::Anim, i as u16)).collect();
    OnDemand::new(world.clone(), files.clone()).fetch(index, &anims, |_, _, data| {
        if let Some(data) = data.and_then(|d| unpack_file(&d)) {
            models.add_anims(&data);
        }
    })?;
    assets.config.set_frame_delays(models.frame_delays());
    Ok((Arc::new(art), Arc::new(models)))
}
