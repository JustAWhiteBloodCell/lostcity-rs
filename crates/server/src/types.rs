//! What things are: every config the server knows, read from the packs that the original builds.

use crate::store::{BlobStore, FileStore};
use lc_cache::interface::Interfaces;
use lc_io::{JagFile, Reader};
use std::{collections::HashMap, path::Path};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// The letters that the original gives to the types of values.
pub mod kind {
    pub const INT: u8 = 105;
    pub const STRING: u8 = 115;
    pub const BOOLEAN: u8 = 49;
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Val {
    Int(i32),
    Str(String),
}

impl Val {
    fn read(r: &mut Reader, kind: u8) -> Val {
        if kind == kind::STRING { Val::Str(r.gstr()) } else { Val::Int(r.g4()) }
    }
    fn default(kind: u8) -> Val {
        match kind {
            kind::STRING => Val::Str(String::new()),
            kind::BOOLEAN => Val::Int(0),
            _ => Val::Int(-1),
        }
    }
}

pub trait Config: Default {
    const FILE: &'static str;
    /// Reads one field. False means that the code is not known.
    fn read(&mut self, code: i32, r: &mut Reader) -> bool;
    fn finish(&mut self) {}
}

/// All the things of one type, by number and by name.
pub struct Table<T> {
    all: Vec<T>,
    names: Vec<String>,
    ids: HashMap<String, i32>,
}

impl<T> Table<T> {
    pub fn get(&self, id: i32) -> Option<&T> {
        self.all.get(usize::try_from(id).ok()?)
    }
    /// One that is known to exist, because an entity or a config refers to it.
    pub fn at(&self, id: i32) -> &T {
        self.get(id).unwrap_or(&self.all[0])
    }
    pub fn len(&self) -> i32 {
        self.all.len() as i32
    }
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
    pub fn id(&self, name: &str) -> Option<i32> {
        self.ids.get(name).copied()
    }
    pub fn name(&self, id: i32) -> &str {
        usize::try_from(id).ok().and_then(|id| self.names.get(id)).map_or("null", |n| n)
    }
    pub fn ids(&self) -> &HashMap<String, i32> {
        &self.ids
    }
    pub fn iter(&self) -> impl Iterator<Item = (i32, &T)> {
        self.all.iter().enumerate().map(|(id, t)| (id as i32, t))
    }
}

fn load<T: Config>(server: &Path, client: Option<&JagFile>) -> Result<Table<T>, Error> {
    let path = server.join(format!("{}.dat", T::FILE));
    let own = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let shared = client.map(|c| c.read(&format!("{}.dat", T::FILE))).transpose()?.unwrap_or_default();
    let (mut own, mut shared) = (Reader::new(&own), Reader::new(&shared));
    let count = own.g2();
    if client.is_some() {
        shared.g2();
    }
    let mut table = Table { all: Vec::new(), names: Vec::new(), ids: HashMap::new() };
    for id in 0..count {
        let mut item = T::default();
        let mut name = String::new();
        for r in [&mut own, &mut shared] {
            while r.remaining() > 0 {
                match r.g1() {
                    0 => break,
                    250 => name = r.gstr(),
                    code => {
                        if !item.read(code, r) {
                            return Err(format!("{} {id}: unknown code {code}, the packs do not match this server", T::FILE).into());
                        }
                    }
                }
            }
        }
        item.finish();
        if !name.is_empty() {
            table.ids.insert(name.clone(), id);
        }
        table.names.push(name);
        table.all.push(item);
    }
    if own.overrun() || shared.overrun() { Err(format!("{} is cut short", path.display()).into()) } else { Ok(table) }
}

/// Extra values that content gives to things.
#[derive(Default, Debug, Clone)]
pub struct Params(Vec<(i32, Val)>);

impl Params {
    fn read(r: &mut Reader) -> Self {
        Params((0..r.g1()).map(|_| (r.g3(), if r.g1() == 1 { Val::Str(r.gstr()) } else { Val::Int(r.g4()) })).collect())
    }
    pub fn get(&self, id: i32) -> Option<&Val> {
        self.0.iter().find(|p| p.0 == id).map(|p| &p.1)
    }
}

pub type Ops = [Option<String>; 5];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MoveRestrict {
    #[default]
    Normal,
    Blocked,
    BlockedNormal,
    Indoors,
    Outdoors,
    NoMove,
    PassThru,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BlockWalk {
    None,
    #[default]
    Npc,
    All,
    Player,
}

#[derive(Debug)]
pub struct NpcType {
    pub name: Option<String>,
    pub desc: Option<String>,
    pub size: i32,
    pub ops: Ops,
    pub vislevel: i32,
    pub regenrate: i32,
    pub category: i32,
    pub wanderrange: i32,
    pub maxrange: i32,
    pub huntrange: i32,
    pub timer: i32,
    pub respawnrate: i32,
    pub stats: [i32; 6],
    pub moverestrict: MoveRestrict,
    pub attackrange: i32,
    pub huntmode: i32,
    pub defaultmode: i32,
    pub members: bool,
    pub blockwalk: BlockWalk,
    pub params: Params,
    /// Where to walk, and how long to stay there.
    pub patrol: Vec<(i32, i32)>,
    pub givechase: bool,
}

impl Default for NpcType {
    fn default() -> Self {
        NpcType {
            name: None,
            desc: None,
            size: 1,
            ops: Ops::default(),
            vislevel: -1,
            regenrate: 100,
            category: -1,
            wanderrange: 5,
            maxrange: -1,
            huntrange: 0,
            timer: -1,
            respawnrate: 100,
            stats: [1; 6],
            moverestrict: MoveRestrict::Normal,
            attackrange: 0,
            huntmode: -1,
            defaultmode: crate::npc::mode::WANDER,
            members: false,
            blockwalk: BlockWalk::Npc,
            params: Params::default(),
            patrol: Vec::new(),
            givechase: true,
        }
    }
}

/// Skips `n` records of `size` bytes that only clients need.
fn skip_list(r: &mut Reader, size: usize) {
    let count = r.g1() as usize;
    r.skip(count * size);
}

impl Config for NpcType {
    const FILE: &'static str = "npc";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 | 60 => skip_list(r, 2),
            2 => self.name = Some(r.gstr()),
            3 => self.desc = Some(r.gstr()),
            12 => self.size = r.g1(),
            13 | 14 | 90..=92 | 97 | 98 | 102 | 103 => r.skip(2),
            17 => r.skip(8),
            18 => self.category = r.g2(),
            26 => self.wanderrange = r.g2(),
            27 => self.maxrange = r.g2(),
            30..=34 => self.ops[code as usize - 30] = Some(r.gstr()),
            35..=39 => drop(r.gstr()),
            40 => skip_list(r, 4),
            74..=79 => self.stats[code as usize - 74] = r.g2(),
            93 | 99 => {}
            95 => self.vislevel = r.g2(),
            100 | 101 => r.skip(1),
            202 => self.huntrange = r.g1(),
            203 => self.timer = r.g2(),
            204 => self.respawnrate = r.g2(),
            206 => {
                self.moverestrict = match r.g1() {
                    1 => MoveRestrict::Blocked,
                    2 => MoveRestrict::BlockedNormal,
                    3 => MoveRestrict::Indoors,
                    4 => MoveRestrict::Outdoors,
                    5 => MoveRestrict::NoMove,
                    6 => MoveRestrict::PassThru,
                    _ => MoveRestrict::Normal,
                }
            }
            207 => self.attackrange = r.g2(),
            208 => {
                self.blockwalk = match r.g1() {
                    0 => BlockWalk::None,
                    2 => BlockWalk::All,
                    3 => BlockWalk::Player,
                    _ => BlockWalk::Npc,
                }
            }
            209 => self.huntmode = r.g1(),
            210 => self.defaultmode = r.g1(),
            211 => self.members = true,
            212 => self.patrol = (0..r.g1()).map(|_| (r.g4(), r.g1())).collect(),
            213 => self.givechase = false,
            214 => self.regenrate = r.g2(),
            249 => self.params = Params::read(r),
            _ => return false,
        }
        true
    }
    fn finish(&mut self) {
        if self.maxrange == -1 {
            self.maxrange = self.wanderrange + 2;
        }
        self.maxrange = self.maxrange.max(self.wanderrange);
    }
}

#[derive(Debug)]
pub struct ObjType {
    pub name: Option<String>,
    pub desc: Option<String>,
    pub stackable: bool,
    pub cost: i32,
    pub members: bool,
    pub ops: Ops,
    pub iops: Ops,
    pub certlink: i32,
    pub certtemplate: i32,
    pub wearpos: i32,
    pub wearpos2: i32,
    pub wearpos3: i32,
    pub weight: i32,
    pub category: i32,
    pub dummyitem: i32,
    pub tradeable: bool,
    pub respawnrate: i32,
    pub params: Params,
}

impl Default for ObjType {
    fn default() -> Self {
        ObjType {
            name: None,
            desc: None,
            stackable: false,
            cost: 1,
            members: false,
            ops: [None, None, Some("Take".into()), None, None],
            iops: [None, None, None, None, Some("Drop".into())],
            certlink: -1,
            certtemplate: -1,
            wearpos: -1,
            wearpos2: -1,
            wearpos3: -1,
            weight: 0,
            category: -1,
            dummyitem: 0,
            tradeable: true,
            respawnrate: 100,
            params: Params::default(),
        }
    }
}

impl Config for ObjType {
    const FILE: &'static str = "obj";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 | 4..=8 | 10 | 24 | 26 | 78 | 79 | 90..=93 | 95 | 110..=112 => r.skip(2),
            2 => self.name = Some(r.gstr()),
            3 => self.desc = Some(r.gstr()),
            11 => self.stackable = true,
            12 => self.cost = r.g4(),
            13 => self.wearpos = r.g1(),
            14 => self.wearpos2 = r.g1(),
            15 => self.tradeable = false,
            16 => self.members = true,
            23 | 25 => r.skip(3),
            27 => self.wearpos3 = r.g1(),
            30..=34 => self.ops[code as usize - 30] = Some(r.gstr()),
            35..=39 => self.iops[code as usize - 35] = Some(r.gstr()),
            40 => skip_list(r, 4),
            75 => self.weight = r.g2b(),
            94 => self.category = r.g2(),
            96 => self.dummyitem = r.g1(),
            97 => self.certlink = r.g2(),
            98 => self.certtemplate = r.g2(),
            100..=109 => r.skip(4),
            113..=115 => r.skip(1),
            201 => self.respawnrate = r.g2(),
            249 => self.params = Params::read(r),
            _ => return false,
        }
        true
    }
}

fn finish_objs(objs: &mut Table<ObjType>, params: &Table<ParamType>, members: bool) {
    for id in 0..objs.all.len() {
        if objs.all[id].certtemplate != -1 {
            // A note takes after the thing that it stands for.
            let link = objs.at(objs.all[id].certlink);
            let name = link.name.clone();
            let article = if name.as_deref().unwrap_or("").to_lowercase().starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
            let desc = format!("Swap this note at any bank for {article} {}.", name.as_deref().unwrap_or("null"));
            let (link_members, cost, tradeable) = (link.members, link.cost, link.tradeable);
            let note = &mut objs.all[id];
            (note.name, note.desc) = (name, Some(desc));
            (note.members, note.cost, note.tradeable, note.stackable) = (link_members, cost, tradeable, true);
        }
        let obj = &mut objs.all[id];
        obj.tradeable &= obj.dummyitem == 0;
        if !members && obj.members {
            let plain = ObjType::default();
            (obj.tradeable, obj.ops, obj.iops, obj.category) = (false, plain.ops, plain.iops, -1);
            obj.params.0.retain(|p| !params.at(p.0).autodisable);
        }
    }
}

#[derive(Debug)]
pub struct LocType {
    pub name: Option<String>,
    pub desc: Option<String>,
    pub width: i32,
    pub length: i32,
    pub blockwalk: bool,
    pub blockrange: bool,
    pub active: bool,
    explicit: Option<bool>,
    solid: bool,
    pub ops: Ops,
    has_ops: bool,
    /// The sides that it cannot be used from.
    pub forceapproach: u32,
    pub category: i32,
    pub params: Params,
    pub multivarbit: i32,
    pub multiloc: Vec<i32>,
}

impl Default for LocType {
    fn default() -> Self {
        LocType {
            name: None,
            desc: None,
            width: 1,
            length: 1,
            blockwalk: true,
            blockrange: true,
            active: false,
            explicit: None,
            solid: false,
            ops: Ops::default(),
            has_ops: false,
            forceapproach: 0,
            category: -1,
            params: Params::default(),
            multivarbit: -1,
            multiloc: Vec::new(),
        }
    }
}

impl Config for LocType {
    const FILE: &'static str = "loc";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => {
                let shapes: Vec<i32> = (0..r.g1()).map(|_| (r.g2(), r.g1()).1).collect();
                self.solid = shapes.first() == Some(&10);
            }
            2 => self.name = Some(r.gstr()),
            3 => self.desc = Some(r.gstr()),
            5 => {
                skip_list(r, 2);
                self.solid = true;
            }
            14 => self.width = r.g1(),
            15 => self.length = r.g1(),
            17 => self.blockwalk = false,
            18 => self.blockrange = false,
            19 => self.explicit = Some(r.g1() == 1),
            21..=23 | 62 | 64 | 73 | 74 => {}
            24 | 60 | 65..=68 | 70..=72 => r.skip(2),
            28 | 29 | 39 | 75 => r.skip(1),
            30..=34 => {
                self.ops[code as usize - 30] = Some(r.gstr());
                self.has_ops = true;
            }
            40 => skip_list(r, 4),
            61 => self.category = r.g2(),
            69 => self.forceapproach = r.g1() as u32,
            77 => {
                self.multivarbit = r.g2();
                self.multiloc = (0..=r.g1()).map(|_| r.g2_opt()).collect();
            }
            249 => self.params = Params::read(r),
            _ => return false,
        }
        true
    }
    fn finish(&mut self) {
        self.active = self.explicit.unwrap_or(self.solid || self.has_ops);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Prey {
    #[default]
    Off,
    Player,
    Npc,
    Obj,
    Loc,
}

/// What must lie between a hunter and its prey.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Vis {
    #[default]
    Off,
    Sight,
    Walk,
}

impl Vis {
    pub fn from_int(v: i32) -> Option<Vis> {
        [Vis::Off, Vis::Sight, Vis::Walk].get(usize::try_from(v).ok()?).copied()
    }
}

/// `value condition limit`, where `&` asks for none of the bits.
#[derive(Debug, Clone, Copy)]
pub struct Test {
    pub condition: char,
    pub limit: i32,
}

impl Test {
    fn read(r: &mut Reader) -> Self {
        Test { condition: r.gstr().chars().next().unwrap_or(' '), limit: r.g4() }
    }
    pub fn holds(&self, value: i32) -> bool {
        match self.condition {
            '>' => value > self.limit,
            '<' => value < self.limit,
            '=' => value == self.limit,
            '!' => value != self.limit,
            '&' => value & self.limit == 0,
            _ => false,
        }
    }
}

/// Which items a hunter counts.
#[derive(Debug, Clone, Copy)]
pub enum Carries {
    Obj(i32),
    Param(i32),
    Category(i32),
}

#[derive(Debug)]
pub struct HuntType {
    pub prey: Prey,
    pub vis: Vis,
    pub not_too_strong: bool,
    pub not_busy: bool,
    pub keep_hunting: bool,
    pub new_mode: i32,
    pub pause_when_alone: bool,
    pub not_combat: i32,
    pub not_combat_self: i32,
    pub afk: bool,
    pub rate: i32,
    pub category: i32,
    pub npc: i32,
    pub obj: i32,
    pub loc: i32,
    pub inv: Option<(i32, Carries, Test)>,
    pub vars: Vec<(i32, Test)>,
}

impl Default for HuntType {
    fn default() -> Self {
        HuntType {
            prey: Prey::Off,
            vis: Vis::Off,
            not_too_strong: false,
            not_busy: false,
            keep_hunting: false,
            new_mode: 0,
            pause_when_alone: true,
            not_combat: -1,
            not_combat_self: -1,
            afk: true,
            rate: 1,
            category: -1,
            npc: -1,
            obj: -1,
            loc: -1,
            inv: None,
            vars: Vec::new(),
        }
    }
}

impl Config for HuntType {
    const FILE: &'static str = "hunt";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.prey = [Prey::Off, Prey::Player, Prey::Npc, Prey::Obj, Prey::Loc].get(r.g1() as usize).copied().unwrap_or_default(),
            2 => self.vis = Vis::from_int(r.g1()).unwrap_or_default(),
            3 => self.not_too_strong = r.g1() == 1,
            4 => self.not_busy = true,
            5 => self.keep_hunting = true,
            6 => self.new_mode = r.g1(),
            7 => self.pause_when_alone = r.g1() == 1,
            8 => self.not_combat = r.g2(),
            9 => self.not_combat_self = r.g2(),
            10 => self.afk = false,
            11 => self.rate = r.g2(),
            12 => self.category = r.g2(),
            13 => self.npc = r.g2(),
            14 => self.obj = r.g2(),
            15 => self.loc = r.g2(),
            16..=18 => {
                let inv = r.g2();
                let id = r.g2();
                let what = [Carries::Obj, Carries::Param, Carries::Category][code as usize - 16](id);
                self.inv = Some((inv, what, Test::read(r)));
            }
            19..=21 => self.vars.push((r.g2_opt(), Test::read(r))),
            _ => return false,
        }
        true
    }
}

#[derive(Debug)]
pub struct SeqType {
    pub priority: i32,
    pub duration: i32,
    /// Frame and delay, where no delay means the frame's own.
    frames: Vec<(i32, i32)>,
}

impl Default for SeqType {
    fn default() -> Self {
        SeqType { priority: 5, duration: 0, frames: Vec::new() }
    }
}

impl Config for SeqType {
    const FILE: &'static str = "seq";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => {
                self.frames = (0..r.g1())
                    .map(|_| {
                        let frame = r.g2();
                        r.g2();
                        (frame, r.g2())
                    })
                    .collect()
            }
            2 | 6 | 7 => r.skip(2),
            3 => skip_list(r, 1),
            4 => {}
            5 => self.priority = r.g1(),
            8..=11 => r.skip(1),
            _ => return false,
        }
        true
    }
}

/// How long each frame of animation shows.
fn frame_delays(store: &FileStore) -> HashMap<i32, i32> {
    let mut delays = HashMap::new();
    for file in 0..store.count(2) {
        let Some(data) = store.read(2, file).and_then(|d| lc_cache::unpack_file(&d).or_else(|| crate::store::gunzip(&d))) else { continue };
        let Some(at) = data.len().checked_sub(8) else { continue };
        let mut meta = Reader::new(&data);
        meta.pos = at;
        let skipped = meta.g2() + 2 + meta.g2() + meta.g2();
        let (mut head, mut lengths) = (Reader::new(&data), Reader::new(&data));
        lengths.pos = skipped as usize;
        for _ in 0..head.g2() {
            let id = head.g2();
            head.g1();
            delays.insert(id, lengths.g1());
        }
    }
    delays
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scope {
    #[default]
    Temp,
    Perm,
    Shared,
}

impl Scope {
    fn read(r: &mut Reader) -> Self {
        match r.g1() {
            1 => Scope::Perm,
            2 => Scope::Shared,
            _ => Scope::Temp,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Stock {
    pub obj: i32,
    pub count: i32,
    pub rate: i32,
}

#[derive(Debug)]
pub struct InvType {
    pub scope: Scope,
    pub size: i32,
    pub stackall: bool,
    pub restock: bool,
    pub allstock: bool,
    pub stock: Vec<Stock>,
    pub protect: bool,
    pub runweight: bool,
    pub dummyinv: bool,
}

impl Default for InvType {
    fn default() -> Self {
        InvType { scope: Scope::Temp, size: 1, stackall: false, restock: false, allstock: false, stock: Vec::new(), protect: true, runweight: false, dummyinv: false }
    }
}

impl Config for InvType {
    const FILE: &'static str = "inv";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.scope = Scope::read(r),
            2 => self.size = r.g2(),
            3 => self.stackall = true,
            4 => self.stock = (0..r.g1()).map(|_| Stock { obj: r.g2(), count: r.g2(), rate: r.g4() }).collect(),
            5 => self.restock = true,
            6 => self.allstock = true,
            7 => self.protect = false,
            8 => self.runweight = true,
            9 => self.dummyinv = true,
            _ => return false,
        }
        true
    }
}

#[derive(Debug)]
pub struct VarpType {
    pub clientcode: i32,
    pub scope: Scope,
    pub kind: u8,
    pub protect: bool,
    pub transmit: bool,
}

impl Default for VarpType {
    fn default() -> Self {
        VarpType { clientcode: 0, scope: Scope::Temp, kind: kind::INT, protect: true, transmit: false }
    }
}

impl Config for VarpType {
    const FILE: &'static str = "varp";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.scope = Scope::read(r),
            2 => self.kind = r.g1() as u8,
            4 => self.protect = false,
            5 => self.clientcode = r.g2(),
            6 => self.transmit = true,
            _ => return false,
        }
        true
    }
}

/// Some bits of a varp, under a name of their own.
#[derive(Debug, Default)]
pub struct VarbitType {
    pub varp: i32,
    pub start: i32,
    pub end: i32,
}

impl VarbitType {
    fn mask(&self) -> i32 {
        ((1i64 << (self.end - self.start + 1)) - 1) as i32
    }
    pub fn get(&self, varp: i32) -> i32 {
        varp >> self.start & self.mask()
    }
    /// The varp with these bits replaced. What does not fit becomes zero.
    pub fn set(&self, varp: i32, value: i32) -> i32 {
        let mask = self.mask();
        let value = if (0..=mask).contains(&value) { value } else { 0 };
        varp & !(mask << self.start) | value << self.start
    }
}

impl Config for VarbitType {
    const FILE: &'static str = "varbit";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        if code == 1 {
            (self.varp, self.start, self.end) = (r.g2(), r.g1(), r.g1());
        }
        code == 1
    }
}

macro_rules! plain_var {
    ($name:ident, $file:literal) => {
        #[derive(Debug)]
        pub struct $name {
            pub kind: u8,
        }
        impl Default for $name {
            fn default() -> Self {
                $name { kind: kind::INT }
            }
        }
        impl Config for $name {
            const FILE: &'static str = $file;
            fn read(&mut self, code: i32, r: &mut Reader) -> bool {
                if code == 1 {
                    self.kind = r.g1() as u8;
                }
                code == 1
            }
        }
    };
}
plain_var!(VarnType, "varn");
plain_var!(VarsType, "vars");

#[derive(Debug)]
pub struct ParamType {
    pub kind: u8,
    pub default: i32,
    pub default_text: Option<String>,
    pub autodisable: bool,
}

impl Default for ParamType {
    fn default() -> Self {
        ParamType { kind: kind::INT, default: -1, default_text: None, autodisable: true }
    }
}

impl ParamType {
    /// The value that `params` gives to this param, or else its default.
    pub fn of(&self, id: i32, params: &Params) -> Val {
        match (self.kind == kind::STRING, params.get(id)) {
            (true, Some(Val::Str(s))) => Val::Str(s.clone()),
            (true, _) => Val::Str(self.default_text.clone().unwrap_or_else(|| "null".into())),
            (false, Some(Val::Int(v))) => Val::Int(*v),
            (false, _) => Val::Int(self.default),
        }
    }
}

impl Config for ParamType {
    const FILE: &'static str = "param";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.kind = r.g1() as u8,
            2 => self.default = r.g4(),
            4 => self.autodisable = false,
            5 => self.default_text = Some(r.gstr()),
            _ => return false,
        }
        true
    }
}

#[derive(Debug)]
pub struct EnumType {
    pub input: u8,
    pub output: u8,
    pub default: i32,
    pub default_text: String,
    pub values: HashMap<i32, Val>,
}

impl Default for EnumType {
    fn default() -> Self {
        EnumType { input: kind::INT, output: kind::INT, default: 0, default_text: "null".into(), values: HashMap::new() }
    }
}

impl EnumType {
    pub fn get(&self, key: i32) -> Val {
        let default = || if self.output == kind::STRING { Val::Str(self.default_text.clone()) } else { Val::Int(self.default) };
        self.values.get(&key).cloned().unwrap_or_else(default)
    }
}

impl Config for EnumType {
    const FILE: &'static str = "enum";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.input = r.g1() as u8,
            2 => self.output = r.g1() as u8,
            3 => self.default_text = r.gstr(),
            4 => self.default = r.g4(),
            5 => self.values.extend((0..r.g2()).map(|_| (r.g4(), Val::Str(r.gstr())))),
            6 => self.values.extend((0..r.g2()).map(|_| (r.g4(), Val::Int(r.g4())))),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct StructType {
    pub params: Params,
}

impl Config for StructType {
    const FILE: &'static str = "struct";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        if code == 249 {
            self.params = Params::read(r);
        }
        code == 249
    }
}

#[derive(Debug)]
pub struct MesanimType {
    /// Which animation goes with one to four lines of talk.
    pub len: [i32; 4],
}

impl Default for MesanimType {
    fn default() -> Self {
        MesanimType { len: [-1; 4] }
    }
}

impl Config for MesanimType {
    const FILE: &'static str = "mesanim";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        let known = (1..=4).contains(&code);
        if known {
            self.len[code as usize - 1] = r.g2();
        }
        known
    }
}

#[derive(Debug, Default)]
pub struct IdkType {
    pub part: i32,
    pub disable: bool,
}

impl Config for IdkType {
    const FILE: &'static str = "idk";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.part = r.g1(),
            2 => skip_list(r, 2),
            3 => self.disable = true,
            40..=69 => r.skip(2),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct SpotanimType;

impl Config for SpotanimType {
    const FILE: &'static str = "spotanim";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 | 2 | 4..=6 | 40..=59 => r.skip(2),
            7 | 8 => r.skip(1),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct DbTableType {
    pub columns: Vec<Column>,
}

#[derive(Debug, Default)]
pub struct Column {
    pub name: String,
    pub kinds: Vec<u8>,
    default: Option<Vec<Val>>,
    pub props: i32,
}

impl Column {
    pub fn indexed(&self) -> bool {
        self.props & 1 != 0
    }
    pub fn blank(&self) -> Vec<Val> {
        self.default.clone().unwrap_or_else(|| self.kinds.iter().map(|&k| Val::default(k)).collect())
    }
}

fn read_values(r: &mut Reader, kinds: &[u8]) -> Vec<Val> {
    let mut out = Vec::new();
    for _ in 0..r.g1() {
        out.extend(kinds.iter().map(|&k| Val::read(r, k)));
    }
    out
}

fn read_kinds(r: &mut Reader) -> Vec<u8> {
    (0..r.g1()).map(|_| r.g1() as u8).collect()
}

impl DbTableType {
    pub fn get(&self, column: usize) -> Result<&Column, String> {
        self.columns.get(column).ok_or_else(|| format!("a table has no column {column}"))
    }
    fn column(&mut self, at: usize) -> &mut Column {
        if self.columns.len() <= at {
            self.columns.resize_with(at + 1, Column::default);
        }
        &mut self.columns[at]
    }
}

impl Config for DbTableType {
    const FILE: &'static str = "dbtable";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => {
                r.g1();
                loop {
                    let setting = r.g1();
                    if setting == 255 || r.overrun() {
                        break;
                    }
                    let kinds = read_kinds(r);
                    let default = (setting & 0x80 != 0).then(|| read_values(r, &kinds));
                    let column = self.column(setting as usize & 0x7f);
                    (column.kinds, column.default) = (kinds, default);
                }
            }
            251 => (0..r.g1()).for_each(|i| self.column(i as usize).name = r.gstr()),
            252 => (0..r.g1()).for_each(|i| self.column(i as usize).props = r.g1()),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct DbRowType {
    pub table: i32,
    pub columns: Vec<(Vec<u8>, Vec<Val>)>,
}

impl Config for DbRowType {
    const FILE: &'static str = "dbrow";
    fn read(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            3 => {
                self.columns.resize(r.g1() as usize, Default::default());
                loop {
                    let column = r.g1() as usize;
                    if column == 255 || r.overrun() {
                        break;
                    }
                    let kinds = read_kinds(r);
                    let values = read_values(r, &kinds);
                    if let Some(at) = self.columns.get_mut(column) {
                        *at = (kinds, values);
                    }
                }
            }
            4 => self.table = r.g2(),
            _ => return false,
        }
        true
    }
}

/// One field of a database column, packed as scripts name it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Field(pub i32);

impl Field {
    pub fn new(table: i32, column: usize, part: i32) -> Self {
        Field((table & 0xffff) << 12 | (column as i32 & 0x7f) << 4 | part & 0xf)
    }
    pub fn table(self) -> i32 {
        self.0 >> 12 & 0xffff
    }
    pub fn column(self) -> usize {
        (self.0 >> 4 & 0x7f) as usize
    }
    /// Which part of a tuple, counted from one, or zero for all of it.
    pub fn part(self) -> i32 {
        self.0 & 0xf
    }
}

#[derive(Default)]
pub struct DbIndex(HashMap<i32, HashMap<Val, Vec<i32>>>);

impl DbIndex {
    fn new(tables: &Table<DbTableType>, rows: &Table<DbRowType>) -> Self {
        let mut index = DbIndex::default();
        for (id, row) in rows.iter() {
            for (at, (kinds, values)) in row.columns.iter().enumerate() {
                if kinds.is_empty() || !tables.at(row.table).columns.get(at).is_some_and(Column::indexed) {
                    continue;
                }
                for (i, value) in values.iter().enumerate() {
                    let field = Field::new(row.table, at, (i % kinds.len()) as i32);
                    index.0.entry(field.0).or_default().entry(value.clone()).or_default().push(id);
                }
            }
        }
        index
    }
    /// The rows with this value, or nothing if the column is not indexed.
    pub fn find(&self, field: Field, value: &Val) -> Option<&[i32]> {
        let rows = self.0.get(&(if field.part() == 0 { field.0 } else { field.0 - 1 }))?;
        Some(rows.get(value).map_or(&[], |r| r))
    }
}

/// Numbers by name.
pub type Names = HashMap<String, i32>;

/// What the server knows about a component beyond what clients do.
#[derive(Debug, Default, Clone)]
pub struct ComponentExtra {
    pub name: String,
    pub overlay: bool,
}

pub struct Types {
    pub members: bool,
    pub npcs: Table<NpcType>,
    pub objs: Table<ObjType>,
    pub locs: Table<LocType>,
    pub hunts: Table<HuntType>,
    pub seqs: Table<SeqType>,
    pub invs: Table<InvType>,
    pub varps: Table<VarpType>,
    pub varbits: Table<VarbitType>,
    pub varns: Table<VarnType>,
    pub varss: Table<VarsType>,
    pub params: Table<ParamType>,
    pub enums: Table<EnumType>,
    pub structs: Table<StructType>,
    pub mesanims: Table<MesanimType>,
    pub idks: Table<IdkType>,
    pub spotanims: Table<SpotanimType>,
    pub dbtables: Table<DbTableType>,
    pub dbrows: Table<DbRowType>,
    pub db: DbIndex,
    pub categories: Vec<String>,
    pub interfaces: Interfaces,
    pub components: Vec<ComponentExtra>,
    pub component_ids: Names,
    /// How long each song plays, in milliseconds.
    pub songs: Vec<Option<f64>>,
    pub fonts: Vec<crate::font::Font>,
    pub inv: i32,
    pub worn: i32,
    /// The varp behind the run button.
    pub run: i32,
}

/// Where the parts of the game are kept.
#[derive(Clone, Debug)]
pub struct Paths {
    /// The packs that the original server builds (`data/pack`).
    pub pack: std::path::PathBuf,
    /// The original's content, for its lists of zones.
    pub content: std::path::PathBuf,
}

impl Paths {
    pub fn maps(&self) -> Result<BlobStore, Error> {
        BlobStore::open(&self.pack.join("server/maps"))
    }
}

impl Types {
    pub fn load(paths: &Paths, files: &FileStore, members: bool) -> Result<Self, Error> {
        let server = &paths.pack.join("server");
        let archive = |name: &str| -> Result<JagFile, Error> {
            let path = paths.pack.join("client").join(name);
            Ok(JagFile::new(std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?)?)
        };
        let config = archive("config")?;
        let client = Some(&config);

        let params = load(server, None)?;
        let mut objs = load(server, client)?;
        finish_objs(&mut objs, &params, members);
        let mut seqs: Table<SeqType> = load(server, client)?;
        let delays = frame_delays(files);
        for seq in &mut seqs.all {
            let long = |&(frame, delay): &(i32, i32)| if delay != 0 { delay } else { delays.get(&frame).copied().unwrap_or(0).max(1) };
            seq.duration = seq.frames.iter().map(long).sum();
        }

        let interfaces = Interfaces::load(&archive("interface")?)?;
        let data = std::fs::read(server.join("interface.dat"))?;
        let mut r = Reader::new(&data);
        r.g2();
        let (mut components, mut component_ids) = (Vec::new(), Names::new());
        while r.remaining() > 0 {
            let id = r.g2();
            let extra = ComponentExtra { name: r.gstr(), overlay: r.g1() == 1 };
            component_ids.insert(extra.name.clone(), id);
            if components.len() <= id as usize {
                components.resize(id as usize + 1, ComponentExtra::default());
            }
            components[id as usize] = extra;
        }

        let data = std::fs::read(server.join("category.dat"))?;
        let mut r = Reader::new(&data);
        let mut categories = Vec::new();
        for id in 0..r.g2() {
            let mut name = format!("category_{id}");
            while r.g1() == 1 {
                name = r.gstr();
            }
            categories.push(name);
        }

        let dbtables = load(server, None)?;
        let dbrows = load(server, None)?;
        let invs: Table<InvType> = load(server, None)?;
        let varps: Table<VarpType> = load(server, client)?;
        let title = archive("title")?;
        let fonts = [("p11_full", false), ("p12_full", false), ("b12_full", false), ("q8_full", true)];
        Ok(Types {
            members,
            npcs: load(server, client)?,
            objs,
            locs: load(server, client)?,
            hunts: load(server, None)?,
            seqs,
            inv: invs.id("inv").ok_or("there is no inv called inv")?,
            worn: invs.id("worn").ok_or("there is no inv called worn")?,
            invs,
            run: varps.iter().filter(|(_, v)| v.clientcode == 7).last().map_or(0, |(id, _)| id),
            varps,
            varbits: load(server, client)?,
            varns: load(server, None)?,
            varss: load(server, None)?,
            params,
            enums: load(server, None)?,
            structs: load(server, None)?,
            mesanims: load(server, None)?,
            idks: load(server, client)?,
            spotanims: load(server, client)?,
            db: DbIndex::new(&dbtables, &dbrows),
            dbtables,
            dbrows,
            categories,
            interfaces,
            components,
            component_ids,
            songs: (0..files.count(3)).map(|id| files.read(3, id).and_then(|d| crate::store::gunzip(&d)).and_then(|d| crate::midi::millis(&d))).collect(),
            fonts: fonts.iter().map(|&(name, quill)| crate::font::Font::load(&title, name, quill)).collect::<Result<_, _>>()?,
        })
    }

    /// How long a song takes, in milliseconds.
    pub fn song(&self, id: i32) -> Option<f64> {
        *self.songs.get(usize::try_from(id).ok()?)?
    }
    pub fn component_name(&self, id: i32) -> &str {
        usize::try_from(id).ok().and_then(|id| self.components.get(id)).map_or("null", |c| &c.name)
    }
}
