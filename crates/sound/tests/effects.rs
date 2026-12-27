//! Every sound effect against `golden/sounds.mts` of the renderer's tests.

use lc_io::{JagFile, crc32};
use lc_sound::Effects;
use std::{collections::HashMap, fs, path::Path};

/// The generator that the reference script uses.
fn random(mut s: u32) -> impl FnMut() -> f64 {
    move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s as f64 / 2f64.powi(32)
    }
}

#[test]
fn effects_match_the_reference() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Ok(data) = fs::read(root.join(".harness/engine/data/pack/client/sounds")) else {
        return eprintln!("skipped: run harness/setup.sh and harness/world.sh start first");
    };
    let sounds = JagFile::new(data).unwrap().read("sounds.dat").unwrap();
    let mut effects = Effects::load(&sounds, random(5));
    let golden = fs::read_to_string(root.join("crates/render/tests/golden/sounds.txt")).unwrap();
    let want: HashMap<_, _> = golden.lines().filter_map(|l| l.split_once(' ')).collect();

    let (mut wrong, mut matched) = (Vec::new(), 0);
    let (start, mut length) = (std::time::Instant::now(), 0);
    for id in 0..effects.len() as u16 {
        for loops in [0, 1, 3] {
            let Some(wave) = effects.play(id, loops) else { continue };
            length += wave.len();
            let name = format!("sound/{id}/{loops}/{}", effects.delay(id));
            let bytes: Vec<u8> = wave.iter().flat_map(|&s| (s as i32).to_le_bytes()).collect();
            let got = format!("{:08x} {}", crc32(&bytes), wave.iter().filter(|&&s| s != 0).count());
            match want.get(name.as_str()) {
                Some(&want) if want == got => matched += 1,
                want => wrong.push(format!("{name}: want {want:?}, got {got}")),
            }
        }
    }
    println!("{length} samples in {:?}", start.elapsed());
    assert!(wrong.is_empty() && matched == want.len(), "{matched} of {} match; {:#?}", want.len(), &wrong[..wrong.len().min(20)]);
}
