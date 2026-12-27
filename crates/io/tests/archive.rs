//! Checks our bzip2 and archive code against real archives and the system `bunzip2`.
use lc_io::{JagFile, Reader, bunzip2, crc32};
use std::{io::Write, path::PathBuf, process::{Command, Stdio}};

fn pack(name: &str) -> Option<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.harness/engine/data/pack/client").join(name);
    let data = std::fs::read(path).ok();
    if data.is_none() {
        eprintln!("skipped: run harness/setup.sh and harness/world.sh start first");
    }
    data
}

#[test]
fn matches_system_bunzip2() {
    for name in ["config", "interface", "media", "title", "textures", "versionlist", "sounds"] {
        let Some(raw) = pack(name) else { return };
        let mut r = Reader::new(&raw);
        let (unpacked, packed) = (r.g3(), r.g3());
        if unpacked == packed {
            continue;
        }
        let ours = bunzip2(&raw[6..], unpacked as usize).unwrap();
        let mut child = Command::new("bunzip2").arg("-c").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let body = [b"BZh1", &raw[6..]].concat();
        let feed = std::thread::spawn(move || stdin.write_all(&body));
        let theirs = child.wait_with_output().unwrap().stdout;
        feed.join().unwrap().unwrap();
        assert_eq!(crc32(&ours), crc32(&theirs), "{name}");
        assert_eq!(ours.len(), unpacked as usize);
    }
}

#[test]
fn reads_files_from_both_archive_kinds() {
    for (name, file) in [("config", "loc.dat"), ("interface", "data"), ("media", "index.dat"), ("versionlist", "map_index")] {
        let Some(raw) = pack(name) else { return };
        let jag = JagFile::new(raw).unwrap();
        assert!(!jag.read(file).unwrap().is_empty(), "{name}/{file}");
        assert!(jag.read("no such file").is_err());
    }
}

#[test]
fn damaged_data_is_an_error_not_a_panic() {
    let Some(raw) = pack("config") else { return };
    for cut in [0, 3, 6, 40, 1000, raw.len() / 2] {
        assert!(JagFile::new(raw[..cut].to_vec()).is_err(), "cut at {cut}");
    }
    for at in (6..3000).step_by(37) {
        let mut bad = raw.clone();
        bad[at] ^= 0x55;
        if let Ok(jag) = JagFile::new(bad) {
            let _ = jag.read("loc.dat");
        }
    }
}
