//! Reads the saves of the original server, without changing them.

use lc_server::{save::Character, store::FileStore, types::*};
use std::path::Path;

#[test]
fn saves_round_trip() {
    let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.harness");
    let paths = Paths { pack: harness.join("engine/data/pack"), content: harness.join("content") };
    let Ok(dir) = std::fs::read_dir(harness.join("engine/data/players/main")) else { return };
    let types = Types::load(&paths, &FileStore::open(&paths.pack).unwrap(), true).unwrap();
    let (mut versions, mut wrong) = ([0; 8], Vec::new());
    for entry in dir {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "sav") {
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        let version = data.get(3).copied().unwrap_or(0) as usize;
        versions[version.min(7)] += 1;
        let name = path.file_name().unwrap().display().to_string();
        match Character::load(&types, &data) {
            Err(e) => wrong.push(format!("{name}: {e}")),
            Ok(c) => {
                let again = c.save(&types);
                let same = if version == 7 { again == data } else { Character::load(&types, &again).unwrap().save(&types) == again };
                if !same {
                    let at = again.iter().zip(&data).position(|(a, b)| a != b);
                    wrong.push(format!("{name}: {} bytes became {}, first different at {at:?}", data.len(), again.len()));
                }
            }
        }
    }
    println!("saves by version: {versions:?}");
    assert!(wrong.is_empty(), "{} saves differ:\n{}", wrong.len(), wrong[..wrong.len().min(10)].join("\n"));
}

#[test]
fn damage_is_noticed() {
    assert!(!Character::verify(&[]) && !Character::verify(&[0x20, 4, 0, 7, 1, 2, 3, 4, 5]));
}
