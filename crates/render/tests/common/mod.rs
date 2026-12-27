//! Compares renderings with hashes recorded from the reference client by `tests/golden/run.sh`.
#![allow(dead_code)]

use lc_io::{JagFile, crc32};
use lc_cache::config::{Configs, SeqType};
use lc_render::{Body, BodySpot, Canvas, Look, Motion, Outfit, Palette, TextureSet};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn pack(name: &str) -> Option<Vec<u8>> {
    let data = std::fs::read(root().join(".harness/engine/data/pack").join(name)).ok();
    if data.is_none() {
        eprintln!("skipped: run harness/setup.sh and harness/world.sh start first");
    }
    data
}

pub fn jag(name: &str) -> Option<JagFile> {
    pack(&format!("client/{name}")).map(|d| JagFile::new(d).unwrap())
}

/// The xorshift generator that the reference scripts use.
pub struct Rng(pub u32);

impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// An integer in `lo..hi`.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo) as u32) as i32
    }
}

pub fn backdrop(width: usize, height: usize) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let i = (x + y * width) as u32;
            canvas.fill_rect(x as i32, y as i32, 1, 1, i.wrapping_mul(0x9e37_79b1) & 0xffffff);
        }
    }
    canvas
}

/// The recorded hashes. Every one must be matched before [`Golden::finish`].
#[derive(Default)]
pub struct Golden {
    want: HashMap<String, (u32, usize)>,
    matched: usize,
    wrong: Vec<String>,
}

impl Golden {
    pub fn load(file: &str) -> Self {
        let path = root().join("crates/render/tests/golden").join(file);
        let want = std::fs::read_to_string(path).unwrap();
        let want = want.lines().map(|l| {
            let mut words = l.split(' ');
            let mut word = || words.next().unwrap();
            (word().to_string(), (u32::from_str_radix(word(), 16).unwrap(), word().parse().unwrap()))
        });
        Golden { want: want.collect(), matched: 0, wrong: Vec::new() }
    }

    pub fn check(&mut self, name: &str, values: impl IntoIterator<Item = i32>) {
        let mut set = 0;
        let bytes: Vec<u8> = values.into_iter().inspect(|&v| set += (v != 0) as usize).flat_map(i32::to_le_bytes).collect();
        let got = (crc32(&bytes) as u32, set);
        match self.want.remove(name) {
            Some(want) if want == got => self.matched += 1,
            want => self.wrong.push(format!("{name}: want {want:x?}, got {got:x?}")),
        }
    }

    /// Compares all 32 bits of every pixel.
    pub fn image(&mut self, name: &str, canvas: &Canvas) {
        self.check(name, canvas.pixels().iter().map(|&p| p as i32));
    }

    pub fn finish(self) {
        let missed = self.want.len();
        for line in self.wrong.iter().take(40) {
            eprintln!("{line}");
        }
        for name in self.want.keys().take(10) {
            eprintln!("not drawn: {name}");
        }
        assert!(self.wrong.is_empty() && missed == 0, "{} matched, {} wrong, {missed} not drawn", self.matched, self.wrong.len());
        println!("{} hashes match", self.matched);
    }
}

/// Reads the on-disk cache: 6-byte index entries that point at chains of 520-byte sectors.
pub struct CacheFiles {
    data: Vec<u8>,
    index: Vec<u8>,
}

impl CacheFiles {
    pub fn open(index: usize) -> Option<Self> {
        Some(CacheFiles { data: pack("main_file_cache.dat")?, index: pack(&format!("main_file_cache.idx{index}"))? })
    }

    pub fn len(&self) -> usize {
        self.index.len() / 6
    }

    pub fn get(&self, id: usize) -> Option<Vec<u8>> {
        let int = |b: &[u8]| b.iter().fold(0, |v, &b| v << 8 | b as usize);
        let entry = self.index.get(id * 6..id * 6 + 6)?;
        let (size, mut sector) = (int(&entry[..3]), int(&entry[3..]));
        if size == 0 || sector == 0 {
            return None;
        }
        let mut stored = Vec::new();
        while stored.len() < size {
            let block = &self.data[sector * 520..];
            stored.extend_from_slice(&block[8..8 + (size - stored.len()).min(512)]);
            sector = int(&block[4..7]);
        }
        lc_cache::unpack_file(&stored)
    }
}

/// Every model and animation, and the configs.
pub fn game() -> Option<(lc_render::RenderAssets, lc_cache::config::Configs)> {
    let (models, anims) = (CacheFiles::open(1)?, CacheFiles::open(2)?);
    let assets = lc_render::RenderAssets::new(models.len());
    for id in 0..models.len() {
        assets.add_model(id as u16, models.get(id).as_deref());
    }
    for data in (0..anims.len()).filter_map(|id| anims.get(id)) {
        assets.add_anims(&data);
    }
    Some((assets, lc_cache::config::Configs::load(&jag("config")?).unwrap()))
}

/// High and low detail.
pub fn palettes() -> Option<[Palette; 2]> {
    let textures = Arc::new(TextureSet::load(&jag("textures")?));
    Some([false, true].map(|low| Palette::new(textures.clone(), 0.8 + 0.5 * 0.03 - 0.015, low)))
}

/// Makes up mobiles, the same ones as the reference scripts.
pub struct Cast<'a> {
    config: &'a Configs,
    wearable: Vec<u16>,
}

impl<'a> Cast<'a> {
    pub fn new(config: &'a Configs) -> Self {
        let wearable = (0..config.objs.len()).filter(|&id| config.objs[id].manwear != -1).map(|id| id as u16).collect();
        Cast { config, wearable }
    }

    pub fn random_seq(&self, r: &mut Rng, wanted: impl Fn(&SeqType) -> bool) -> i32 {
        loop {
            let id = r.range(0, self.config.seqs.len() as i32);
            if wanted(&self.config.seqs[id as usize]) {
                return id;
            }
        }
    }

    pub fn frame_of(&self, r: &mut Rng, seq: i32) -> i32 {
        if seq == -1 { 0 } else { r.range(0, self.config.seqs[seq as usize].frames.len() as i32) }
    }

    pub fn body(&self, r: &mut Rng, look: Look, ready: i32, walk: i32, anim: i32) -> Body {
        let move_anim = [ready, walk][r.range(0, 2) as usize];
        let motion = Motion {
            move_anim,
            move_anim_frame: self.frame_of(r, move_anim),
            anim,
            anim_frame: self.frame_of(r, anim),
            anim_delay: (r.range(0, 5) == 0) as i32,
            ready_anim: ready,
        };
        let spot = (r.range(0, 3) == 0).then(|| {
            let id = r.range(0, self.config.spots.len() as i32) as u16;
            BodySpot { id, frame: self.frame_of(r, self.config.spots[id as usize].anim), height: r.range(0, 200) }
        });
        Body { look, motion, spot, carried: None, still: false, reaches: false }
    }

    /// A player in random clothes, doing something.
    pub fn player(&self, r: &mut Rng, id: u32) -> Body {
        let mut outfit = Outfit { gender: (id & 1) as u8, ..Default::default() };
        for worn in &mut outfit.worn {
            *worn = match r.range(0, 3) {
                1 => 256 + r.range(0, self.config.idks.len() as i32) as u16,
                2 => 512 + self.wearable[r.range(0, self.wearable.len() as i32) as usize],
                _ => 0,
            };
        }
        for (colour, choices) in outfit.colours.iter_mut().zip([12, 16, 16, 6, 8]) {
            *colour = r.range(0, choices) as u8;
        }
        let kind = r.range(0, 4);
        let anim = if kind == 0 {
            -1
        } else {
            self.random_seq(r, |s| s.frames.len() > 1 && (kind != 1 || !s.walkmerge.is_empty()) && (kind != 2 || s.replaceheldright >= 0))
        };
        let mut body = self.body(r, Look::Player(outfit), 808, 819, anim);
        if id % 10 == 9 {
            body.look = Look::Disguise(r.range(0, 100) as u16);
        }
        body.still = id % 10 == 8;
        body
    }
}
