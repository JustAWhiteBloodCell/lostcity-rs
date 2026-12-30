use lc_server::{store::FileStore, types::*};

fn paths() -> Option<Paths> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pack = std::env::var_os("LC_PACK").map_or_else(|| root.join(".harness/engine/data/pack"), Into::into);
    pack.exists().then(|| Paths { pack, content: root.join(".harness/content") })
}

#[test]
fn everything_loads() {
    let Some(paths) = paths() else { return };
    let files = FileStore::open(&paths.pack).unwrap();
    let types = Types::load(&paths, &files, true).unwrap();
    let cook = types.npcs.id("cooksquestrange").or(types.npcs.id("cook")).unwrap();
    assert_eq!(types.npcs.at(cook).name.as_deref(), Some("Cook"));
    println!("{} npcs, {} objs, {} locs, {} seqs", types.npcs.len(), types.objs.len(), types.locs.len(), types.seqs.len());
    let maps = paths.maps().unwrap();
    assert!(maps.keys("m").count() > 100);
}
