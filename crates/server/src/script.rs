//! The compiled RuneScript that the original's build makes: every quest, skill, shop and drop.

use crate::types::Error;
use lc_io::Reader;
use std::{collections::HashMap, path::Path, sync::Arc};

/// The version of the compiler whose scripts can be read.
const COMPILER: i32 = 27;

#[derive(Default)]
pub struct Script {
    pub id: i32,
    /// Such as `[opnpc1,cook]`.
    pub name: String,
    /// The path of the source.
    pub source: String,
    /// The trigger, and what it is for.
    pub key: i32,
    /// The types of the arguments.
    pub params: Vec<u8>,
    /// From which instruction on a line of the source is meant.
    lines: Vec<(i32, i32)>,
    pub int_locals: usize,
    pub str_locals: usize,
    pub int_args: usize,
    pub str_args: usize,
    pub switches: Vec<HashMap<i32, i32>>,
    /// Commands with their operands. For text that is a place in `texts`.
    pub code: Vec<(u16, i32)>,
    pub texts: Vec<String>,
}

/// Text that ends in a zero.
fn text(r: &mut Reader) -> String {
    let mut out = String::new();
    loop {
        match r.g1() {
            0 => return out,
            c => out.push(c as u8 as char),
        }
    }
}

impl Script {
    fn decode(id: i32, data: &[u8]) -> Option<Script> {
        use crate::op::*;
        let mut r = Reader::new(data);
        r.pos = data.len().checked_sub(2)?;
        let trailer = data.len().checked_sub(r.g2() as usize + 14)?;
        r.pos = trailer;
        let count = usize::try_from(r.g4()).ok()?;
        let [int_locals, str_locals, int_args, str_args] = std::array::from_fn(|_| r.g2() as usize);
        let switches = (0..r.g1()).map(|_| (0..r.g2()).map(|_| (r.g4(), r.g4())).collect()).collect();

        r.pos = 0;
        let (name, source, key) = (text(&mut r), text(&mut r), r.g4());
        let params = (0..r.g1()).map(|_| r.g1() as u8).collect();
        let lines = (0..r.g2()).map(|_| (r.g4(), r.g4())).collect();
        let (mut code, mut texts) = (Vec::new(), Vec::new());
        while r.pos < trailer {
            let op = r.g2() as u16;
            let operand = match op {
                PUSH_CONSTANT_STRING => {
                    texts.push(text(&mut r));
                    texts.len() as i32 - 1
                }
                RETURN | POP_INT_DISCARD | POP_STRING_DISCARD | GOSUB | JUMP | 101.. => r.g1(),
                _ => r.g4(),
            };
            code.push((op, operand));
        }
        let script = Script { id, name, source, key, params, lines, int_locals, str_locals, int_args, str_args, switches, code, texts };
        (script.code.len() == count && !r.overrun()).then_some(script)
    }

    /// A script made by hand.
    pub fn of_code(name: &str, code: Vec<(u16, i32)>, texts: Vec<String>) -> Script {
        let (source, params, lines, switches) = Default::default();
        Script { id: -1, name: name.into(), source, key: -1, params, lines, int_locals: 0, str_locals: 0, int_args: 0, str_args: 0, switches, code, texts }
    }

    pub fn trigger(&self) -> i32 {
        self.key & 0xff
    }

    /// Where an instruction comes from, as `cook.rs2:12`.
    pub fn place(&self, pc: i32) -> String {
        let next = self.lines.iter().position(|l| l.0 > pc).unwrap_or(self.lines.len());
        let line = next.checked_sub(1).map_or(0, |at| self.lines[at].1);
        format!("{}:{line}", self.source.rsplit(['/', '\\']).next().unwrap_or_default())
    }
}

#[derive(Default)]
pub struct Scripts {
    all: Vec<Option<Arc<Script>>>,
    names: HashMap<String, i32>,
    keys: HashMap<i32, i32>,
}

impl Scripts {
    /// Reads `script.dat` and `script.idx`.
    pub fn load(server: &Path) -> Result<Self, Error> {
        let read = |name: &str| std::fs::read(server.join(name)).map_err(|e| format!("{}: {e}", server.join(name).display()));
        let (dat, idx) = (read("script.dat")?, read("script.idx")?);
        let (mut dat, mut idx) = (Reader::new(&dat), Reader::new(&idx));
        let count = dat.g4();
        idx.skip(4);
        let version = dat.g4();
        if version != COMPILER {
            return Err(format!("the scripts were made by version {version} of the compiler, and only version {COMPILER} can be read: build the content again").into());
        }
        let mut scripts = Scripts::default();
        for id in 0..count {
            let size = idx.g4() as usize;
            let script = (size > 0).then(|| Script::decode(id, dat.gdata(size)).ok_or_else(|| format!("script {id} is damaged"))).transpose()?;
            if let Some(script) = &script {
                scripts.names.insert(script.name.clone(), id);
                scripts.keys.insert(script.key, id);
            }
            scripts.all.push(script.map(Arc::new));
        }
        if dat.overrun() || idx.overrun() { Err("script.dat is cut short".into()) } else { Ok(scripts) }
    }

    pub fn get(&self, id: i32) -> Option<&Arc<Script>> {
        self.all.get(usize::try_from(id).ok()?)?.as_ref()
    }
    pub fn by_name(&self, name: &str) -> Option<&Arc<Script>> {
        self.get(*self.names.get(name)?)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Script>> {
        self.all.iter().flatten()
    }

    fn by_key(&self, key: i32) -> Option<&Arc<Script>> {
        self.get(*self.keys.get(&key)?)
    }
    /// The script for a type, or else for its category, or else for anything.
    pub fn find(&self, trigger: i32, kind: i32, category: i32) -> Option<&Arc<Script>> {
        self.by_key(trigger | 2 << 8 | kind << 10).or_else(|| self.by_key(trigger | 1 << 8 | category << 10)).or_else(|| self.by_key(trigger))
    }
    /// The script for exactly this type, or this category, or for anything if both are -1.
    pub fn find_exact(&self, trigger: i32, kind: i32, category: i32) -> Option<&Arc<Script>> {
        match (kind, category) {
            (-1, -1) => self.by_key(trigger),
            (-1, _) => self.by_key(trigger | 1 << 8 | category << 10),
            _ => self.by_key(trigger | 2 << 8 | kind << 10),
        }
    }
}
