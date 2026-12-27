//! Config records from the `config` archive. Field names follow the reference client.
//! Ids that may be absent are `-1`, as on the wire.

use crate::CacheError;
use lc_io::{JagFile, Reader};
use std::sync::OnceLock;

type Text = Option<Box<str>>;
pub type Ops = [Text; 5];

fn text(r: &mut Reader) -> Text {
    Some(r.gstr().into())
}

/// An option string, where `hidden` means "no option".
fn op(r: &mut Reader) -> Text {
    let s = r.gstr();
    (!s.eq_ignore_ascii_case("hidden")).then(|| s.into())
}

fn ids(r: &mut Reader) -> Box<[u16]> {
    (0..r.g1()).map(|_| r.g2() as u16).collect()
}

/// Source and destination colour pairs.
fn recolours(r: &mut Reader) -> Box<[(u16, u16)]> {
    (0..r.g1()).map(|_| (r.g2() as u16, r.g2() as u16)).collect()
}

trait Record: Default {
    const FILE: &'static str;
    /// Applies one opcode. Returns false if it is unknown.
    fn field(&mut self, code: i32, r: &mut Reader) -> bool;
    fn finish(&mut self) {}
}

fn load<T: Record>(config: &JagFile) -> Result<Vec<T>, CacheError> {
    let data = config.read(T::FILE)?;
    let mut r = Reader::new(&data);
    let count = r.g2() as usize;
    let mut list = Vec::with_capacity(count);
    for id in 0..count {
        let mut record = T::default();
        loop {
            match r.g1() {
                0 => break,
                code if record.field(code, &mut r) => {}
                code => return Err(CacheError::UnknownCode { file: T::FILE, id, code }),
            }
        }
        record.finish();
        list.push(record);
    }
    if r.overrun() { Err(CacheError::Truncated(T::FILE)) } else { Ok(list) }
}

#[derive(Debug, Clone)]
pub struct LocType {
    /// Model ids, each with its shape when `has_shapes`; otherwise they all belong to shape 10.
    pub models: Box<[(u16, u8)]>,
    pub has_shapes: bool,
    pub name: Text,
    pub desc: Text,
    pub recol: Box<[(u16, u16)]>,
    pub width: u8,
    pub length: u8,
    pub blockwalk: bool,
    pub blockrange: bool,
    pub active: bool,
    pub hillskew: bool,
    pub sharelight: bool,
    pub occlude: bool,
    pub anim: i32,
    pub wallwidth: i32,
    pub ambient: i32,
    pub contrast: i32,
    pub op: Ops,
    pub mapfunction: i32,
    pub mapscene: i32,
    pub mirror: bool,
    pub shadow: bool,
    pub resizex: i32,
    pub resizey: i32,
    pub resizez: i32,
    pub offsetx: i32,
    pub offsety: i32,
    pub offsetz: i32,
    pub forceapproach: u8,
    pub forcedecor: bool,
    pub breakroutefinding: bool,
    pub raiseobject: i32,
    pub multiloc: Box<[i32]>,
    pub multivarbit: i32,
    /// The variable that chooses if there is no varbit, on worlds of rs-sdk.
    pub multivarp: i32,
    explicit_active: i32,
    /// Whether any option was given, including `hidden` ones.
    has_ops: bool,
}

impl Default for LocType {
    fn default() -> Self {
        LocType {
            models: Box::default(),
            has_shapes: false,
            name: None,
            desc: None,
            recol: Box::default(),
            width: 1,
            length: 1,
            blockwalk: true,
            blockrange: true,
            active: false,
            hillskew: false,
            sharelight: false,
            occlude: false,
            anim: -1,
            wallwidth: 16,
            ambient: 0,
            contrast: 0,
            op: Ops::default(),
            mapfunction: -1,
            mapscene: -1,
            mirror: false,
            shadow: true,
            resizex: 128,
            resizey: 128,
            resizez: 128,
            offsetx: 0,
            offsety: 0,
            offsetz: 0,
            forceapproach: 0,
            forcedecor: false,
            breakroutefinding: false,
            raiseobject: -1,
            multiloc: Box::default(),
            multivarbit: -1,
            multivarp: -1,
            explicit_active: -1,
            has_ops: false,
        }
    }
}

impl LocType {
    /// Whether the scene graph would hold anything for this loc: it drops locs without a model.
    pub fn is_visible(&self, shape: u8) -> bool {
        // A straight centrepiece model also serves the diagonal, and one decor model serves all five.
        let shape = match shape {
            11 => 10,
            5..=8 => 4,
            s => s,
        };
        self.anim != -1
            || !self.multiloc.is_empty()
            || if self.has_shapes { self.models.iter().any(|m| m.1 == shape) } else { shape == 10 && !self.models.is_empty() }
    }
}

/// What something looks like by the value of a varbit or, on worlds of rs-sdk, of a variable: these
/// name both, of which one is 65535 for none.
fn variants(r: &mut Reader) -> (i32, i32, Box<[i32]>) {
    let bits = r.g2_opt();
    let var = if bits == -1 || r.peek2() == 0xffff { r.g2_opt() } else { -1 };
    (bits, var, (0..=r.g1()).map(|_| r.g2_opt()).collect())
}

/// Which of them it is now, if any.
fn variant(varbits: &[VarBitType], varps: &[i32], bits: i32, var: i32, all: &[i32]) -> Option<u16> {
    let value = match varbits.get(bits as usize) {
        Some(bits) => bits.extract(*varps.get(bits.basevar as usize)?),
        None => *varps.get(var as usize)?,
    };
    u16::try_from(*all.get(value as usize)?).ok()
}

impl Record for LocType {
    const FILE: &'static str = "loc.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => {
                let models: Box<[_]> = (0..r.g1()).map(|_| (r.g2() as u16, r.g1() as u8)).collect();
                if !models.is_empty() {
                    self.models = models;
                    self.has_shapes = true;
                }
            }
            2 => self.name = text(r),
            3 => self.desc = text(r),
            5 => {
                let models: Box<[_]> = (0..r.g1()).map(|_| (r.g2() as u16, 10)).collect();
                if !models.is_empty() {
                    self.models = models;
                    self.has_shapes = false;
                }
            }
            14 => self.width = r.g1() as u8,
            15 => self.length = r.g1() as u8,
            17 => self.blockwalk = false,
            18 => self.blockrange = false,
            19 => {
                // One loc has this twice, 1 before 0, and stays active.
                self.explicit_active = r.g1();
                self.active |= self.explicit_active == 1;
            }
            21 => self.hillskew = true,
            22 => self.sharelight = true,
            23 => self.occlude = true,
            24 => self.anim = r.g2_opt(),
            28 => self.wallwidth = r.g1(),
            29 => self.ambient = r.g1b(),
            39 => self.contrast = r.g1b(),
            30..=34 => {
                self.has_ops = true;
                self.op[code as usize - 30] = op(r);
            }
            40 => self.recol = recolours(r),
            60 => self.mapfunction = r.g2(),
            62 => self.mirror = true,
            64 => self.shadow = false,
            65 => self.resizex = r.g2(),
            66 => self.resizey = r.g2(),
            67 => self.resizez = r.g2(),
            68 => self.mapscene = r.g2(),
            69 => self.forceapproach = r.g1() as u8,
            70 => self.offsetx = r.g2b(),
            71 => self.offsety = r.g2b(),
            72 => self.offsetz = r.g2b(),
            73 => self.forcedecor = true,
            74 => self.breakroutefinding = true,
            75 => self.raiseobject = r.g1(),
            77 => (self.multivarbit, self.multivarp, self.multiloc) = variants(r),
            _ => return false,
        }
        true
    }

    fn finish(&mut self) {
        if self.explicit_active == -1 {
            let centrepiece = !self.models.is_empty() && (!self.has_shapes || self.models[0].1 == 10);
            self.active = centrepiece || self.has_ops;
        }
        if self.breakroutefinding {
            self.blockwalk = false;
            self.blockrange = false;
        }
        if self.raiseobject == -1 {
            self.raiseobject = self.blockwalk as i32;
        }
    }
}

#[derive(Debug, Clone)]
pub struct NpcType {
    pub name: Text,
    pub desc: Text,
    pub size: i32,
    pub models: Box<[u16]>,
    pub heads: Box<[u16]>,
    pub readyanim: i32,
    pub walkanim: i32,
    pub walkanim_b: i32,
    pub walkanim_r: i32,
    pub walkanim_l: i32,
    pub recol: Box<[(u16, u16)]>,
    pub op: Ops,
    pub minimap: bool,
    pub vislevel: i32,
    pub resizeh: i32,
    pub resizev: i32,
    pub alwaysontop: bool,
    pub ambient: i32,
    pub contrast: i32,
    pub headicon: i32,
    pub turnspeed: i32,
    /// Other NPCs that this one looks like, on worlds of rs-sdk.
    pub multinpc: Box<[i32]>,
    pub multivarbit: i32,
    pub multivarp: i32,
}

impl Default for NpcType {
    fn default() -> Self {
        NpcType {
            name: None,
            desc: None,
            size: 1,
            models: Box::default(),
            heads: Box::default(),
            readyanim: -1,
            walkanim: -1,
            walkanim_b: -1,
            walkanim_r: -1,
            walkanim_l: -1,
            recol: Box::default(),
            op: Ops::default(),
            minimap: true,
            vislevel: -1,
            resizeh: 128,
            resizev: 128,
            alwaysontop: false,
            ambient: 0,
            contrast: 0,
            headicon: -1,
            turnspeed: 32,
            multinpc: Box::default(),
            multivarbit: -1,
            multivarp: -1,
        }
    }
}

impl Record for NpcType {
    const FILE: &'static str = "npc.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.models = ids(r),
            2 => self.name = text(r),
            3 => self.desc = text(r),
            12 => self.size = r.g1b(),
            13 => self.readyanim = r.g2(),
            14 => self.walkanim = r.g2(),
            17 => {
                self.walkanim = r.g2();
                self.walkanim_b = r.g2();
                self.walkanim_r = r.g2();
                self.walkanim_l = r.g2();
            }
            30..=34 => self.op[code as usize - 30] = op(r),
            40 => self.recol = recolours(r),
            60 => self.heads = ids(r),
            90..=92 => r.skip(2),
            93 => self.minimap = false,
            95 => self.vislevel = r.g2(),
            97 => self.resizeh = r.g2(),
            98 => self.resizev = r.g2(),
            99 => self.alwaysontop = true,
            100 => self.ambient = r.g1b(),
            101 => self.contrast = r.g1b() * 5,
            102 => self.headicon = r.g2(),
            103 => self.turnspeed = r.g2(),
            106 => (self.multivarbit, self.multivarp, self.multinpc) = variants(r),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct ObjType {
    pub model: u16,
    pub name: Text,
    pub desc: Text,
    pub recol: Box<[(u16, u16)]>,
    pub zoom2d: i32,
    pub xan2d: i32,
    pub yan2d: i32,
    pub zan2d: i32,
    pub xof2d: i32,
    pub yof2d: i32,
    pub stackable: bool,
    pub cost: i32,
    pub members: bool,
    /// Options when lying on the ground.
    pub op: Ops,
    /// Options when in the backpack.
    pub iop: Ops,
    pub manwear: i32,
    pub manwear2: i32,
    pub manwear3: i32,
    pub manwear_offset: i32,
    pub womanwear: i32,
    pub womanwear2: i32,
    pub womanwear3: i32,
    pub womanwear_offset: i32,
    pub manhead: i32,
    pub manhead2: i32,
    pub womanhead: i32,
    pub womanhead2: i32,
    /// Other objects to draw at given counts, as (object, count).
    pub count_obj: Box<[(u16, u16)]>,
    pub certlink: i32,
    pub certtemplate: i32,
    pub resizex: i32,
    pub resizey: i32,
    pub resizez: i32,
    pub ambient: i32,
    pub contrast: i32,
    pub team: u8,
}

impl Default for ObjType {
    fn default() -> Self {
        ObjType {
            model: 0,
            name: None,
            desc: None,
            recol: Box::default(),
            zoom2d: 2000,
            xan2d: 0,
            yan2d: 0,
            zan2d: 0,
            xof2d: 0,
            yof2d: 0,
            stackable: false,
            cost: 1,
            members: false,
            op: Ops::default(),
            iop: Ops::default(),
            manwear: -1,
            manwear2: -1,
            manwear3: -1,
            manwear_offset: 0,
            womanwear: -1,
            womanwear2: -1,
            womanwear3: -1,
            womanwear_offset: 0,
            manhead: -1,
            manhead2: -1,
            womanhead: -1,
            womanhead2: -1,
            count_obj: Box::default(),
            certlink: -1,
            certtemplate: -1,
            resizex: 128,
            resizey: 128,
            resizez: 128,
            ambient: 0,
            contrast: 0,
            team: 0,
        }
    }
}

impl Record for ObjType {
    const FILE: &'static str = "obj.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.model = r.g2() as u16,
            2 => self.name = text(r),
            3 => self.desc = text(r),
            4 => self.zoom2d = r.g2(),
            5 => self.xan2d = r.g2(),
            6 => self.yan2d = r.g2(),
            7 => self.xof2d = r.g2b(),
            8 => self.yof2d = r.g2b(),
            10 => r.skip(2),
            11 => self.stackable = true,
            12 => self.cost = r.g4(),
            16 => self.members = true,
            23 => {
                self.manwear = r.g2();
                self.manwear_offset = r.g1b();
            }
            24 => self.manwear2 = r.g2(),
            25 => {
                self.womanwear = r.g2();
                self.womanwear_offset = r.g1b();
            }
            26 => self.womanwear2 = r.g2(),
            30..=34 => self.op[code as usize - 30] = op(r),
            35..=39 => self.iop[code as usize - 35] = text(r),
            40 => self.recol = recolours(r),
            78 => self.manwear3 = r.g2(),
            79 => self.womanwear3 = r.g2(),
            90 => self.manhead = r.g2(),
            91 => self.womanhead = r.g2(),
            92 => self.manhead2 = r.g2(),
            93 => self.womanhead2 = r.g2(),
            95 => self.zan2d = r.g2(),
            97 => self.certlink = r.g2(),
            98 => self.certtemplate = r.g2(),
            100..=109 => {
                if self.count_obj.is_empty() {
                    self.count_obj = vec![(0, 0); 10].into();
                }
                self.count_obj[code as usize - 100] = (r.g2() as u16, r.g2() as u16);
            }
            110 => self.resizex = r.g2(),
            111 => self.resizey = r.g2(),
            112 => self.resizez = r.g2(),
            113 => self.ambient = r.g1b(),
            114 => self.contrast = r.g1b() * 5,
            115 => self.team = r.g1() as u8,
            _ => return false,
        }
        true
    }

    fn finish(&mut self) {
        self.count_obj = self.count_obj.iter().copied().filter(|c| c.1 != 0).collect();
    }
}

/// Fills in bank notes, which only store a template and the item they stand for.
fn link_certs(objs: &mut [ObjType]) {
    for id in 0..objs.len() {
        let obj = &objs[id];
        if obj.certtemplate == -1 {
            continue;
        }
        let (Some(template), Some(link)) = (objs.get(obj.certtemplate as usize), objs.get(obj.certlink as usize)) else { continue };
        let name = link.name.as_deref().unwrap_or("null");
        let article = if name.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" };
        objs[id] = ObjType {
            model: template.model,
            zoom2d: template.zoom2d,
            xan2d: template.xan2d,
            yan2d: template.yan2d,
            zan2d: template.zan2d,
            xof2d: template.xof2d,
            yof2d: template.yof2d,
            recol: template.recol.clone(),
            desc: Some(format!("Swap this note at any bank for {article} {name}.").into()),
            name: link.name.clone(),
            members: link.members,
            cost: link.cost,
            stackable: true,
            ..obj.clone()
        };
    }
}

/// What an animation does to movement, before and after it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveMode {
    DelayMove = 0,
    /// Delay the animation (before) or abort it (after).
    DelayOrAbortAnim = 1,
    Merge = 2,
}

#[derive(Debug, Clone)]
pub struct SeqFrame {
    pub frame: i32,
    pub iframe: i32,
    /// Zero means the delay stored with the frame itself.
    pub delay: i32,
}

#[derive(Debug, Clone)]
pub struct SeqType {
    pub frames: Box<[SeqFrame]>,
    pub loops: i32,
    pub walkmerge: Box<[i32]>,
    pub reachforward: bool,
    pub priority: i32,
    pub replaceheldleft: i32,
    pub replaceheldright: i32,
    pub maxloops: i32,
    pub preanim_move: MoveMode,
    pub postanim_move: MoveMode,
    pub duplicatebehaviour: i32,
    pre: i32,
    post: i32,
}

impl Default for SeqType {
    fn default() -> Self {
        SeqType {
            frames: Box::default(),
            loops: -1,
            walkmerge: Box::default(),
            reachforward: false,
            priority: 5,
            replaceheldleft: -1,
            replaceheldright: -1,
            maxloops: 99,
            preanim_move: MoveMode::DelayMove,
            postanim_move: MoveMode::DelayMove,
            duplicatebehaviour: 0,
            pre: -1,
            post: -1,
        }
    }
}

impl Record for SeqType {
    const FILE: &'static str = "seq.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.frames = (0..r.g1()).map(|_| SeqFrame { frame: r.g2(), iframe: r.g2_opt(), delay: r.g2() }).collect(),
            2 => self.loops = r.g2(),
            3 => self.walkmerge = (0..r.g1()).map(|_| r.g1()).chain([9_999_999]).collect(),
            4 => self.reachforward = true,
            5 => self.priority = r.g1(),
            6 => self.replaceheldleft = r.g2(),
            7 => self.replaceheldright = r.g2(),
            8 => self.maxloops = r.g1(),
            9 => self.pre = r.g1(),
            10 => self.post = r.g1(),
            11 => self.duplicatebehaviour = r.g1(),
            12 => r.skip(4),
            _ => return false,
        }
        true
    }

    fn finish(&mut self) {
        if self.frames.is_empty() {
            self.frames = Box::new([SeqFrame { frame: -1, iframe: -1, delay: -1 }]);
        }
        let mode = |v| match v {
            -1 if self.walkmerge.is_empty() => MoveMode::DelayMove,
            -1 => MoveMode::Merge,
            0 => MoveMode::DelayMove,
            1 => MoveMode::DelayOrAbortAnim,
            _ => MoveMode::Merge,
        };
        (self.preanim_move, self.postanim_move) = (mode(self.pre), mode(self.post));
    }
}

#[derive(Debug, Clone)]
pub struct SpotType {
    pub model: u16,
    pub anim: i32,
    pub recol_s: [u16; 10],
    pub recol_d: [u16; 10],
    pub resizeh: i32,
    pub resizev: i32,
    pub angle: i32,
    pub ambient: i32,
    pub contrast: i32,
}

impl Default for SpotType {
    fn default() -> Self {
        SpotType { model: 0, anim: -1, recol_s: [0; 10], recol_d: [0; 10], resizeh: 128, resizev: 128, angle: 0, ambient: 0, contrast: 0 }
    }
}

impl Record for SpotType {
    const FILE: &'static str = "spotanim.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.model = r.g2() as u16,
            2 => self.anim = r.g2(),
            4 => self.resizeh = r.g2(),
            5 => self.resizev = r.g2(),
            6 => self.angle = r.g2(),
            7 => self.ambient = r.g1(),
            8 => self.contrast = r.g1(),
            40..=49 => self.recol_s[code as usize - 40] = r.g2() as u16,
            50..=59 => self.recol_d[code as usize - 50] = r.g2() as u16,
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct VarpType {
    pub clientcode: i32,
}

impl Record for VarpType {
    const FILE: &'static str = "varp.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 | 2 => r.skip(1),
            3 | 4 | 6 | 8 | 11 | 13 => {}
            5 => self.clientcode = r.g2(),
            7 | 12 => r.skip(4),
            10 => drop(r.gstr()),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct VarBitType {
    pub basevar: u16,
    pub startbit: u8,
    pub endbit: u8,
}

impl VarBitType {
    pub fn extract(&self, varp: i32) -> i32 {
        let bits = (self.endbit.saturating_sub(self.startbit) as u32 + 1).min(32);
        varp >> (self.startbit & 31) & (u32::MAX >> (32 - bits)) as i32
    }
}

impl Record for VarBitType {
    const FILE: &'static str = "varbit.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => {
                self.basevar = r.g2() as u16;
                self.startbit = r.g1() as u8;
                self.endbit = r.g1() as u8;
            }
            2 => {}
            3 | 4 => r.skip(4),
            10 => drop(r.gstr()),
            _ => return false,
        }
        true
    }
}

/// A body part from the character design screen.
#[derive(Debug, Clone)]
pub struct IdkType {
    pub part: i32,
    pub models: Box<[u16]>,
    pub recol_s: [u16; 10],
    pub recol_d: [u16; 10],
    pub heads: [i32; 10],
    pub disable: bool,
}

impl Default for IdkType {
    fn default() -> Self {
        IdkType { part: -1, models: Box::default(), recol_s: [0; 10], recol_d: [0; 10], heads: [-1; 10], disable: false }
    }
}

impl Record for IdkType {
    const FILE: &'static str = "idk.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.part = r.g1(),
            2 => self.models = ids(r),
            3 => self.disable = true,
            40..=49 => self.recol_s[code as usize - 40] = r.g2() as u16,
            50..=59 => self.recol_d[code as usize - 50] = r.g2() as u16,
            60..=69 => self.heads[code as usize - 60] = r.g2(),
            _ => return false,
        }
        true
    }
}

/// A floor colour or texture. Derived HSL values belong to the renderer.
#[derive(Debug, Clone)]
pub struct FloType {
    pub colour: i32,
    pub texture: i32,
    pub overlay: bool,
    pub occlude: bool,
    pub name: Text,
}

impl Default for FloType {
    fn default() -> Self {
        FloType { colour: 0, texture: -1, overlay: false, occlude: true, name: None }
    }
}

impl Record for FloType {
    const FILE: &'static str = "flo.dat";

    fn field(&mut self, code: i32, r: &mut Reader) -> bool {
        match code {
            1 => self.colour = r.g3(),
            2 => self.texture = r.g1(),
            3 => self.overlay = true,
            5 => self.occlude = false,
            6 => self.name = text(r),
            _ => return false,
        }
        true
    }
}

/// Every config table, indexed by id.
#[derive(Default)]
pub struct Configs {
    pub locs: Vec<LocType>,
    pub npcs: Vec<NpcType>,
    pub objs: Vec<ObjType>,
    pub seqs: Vec<SeqType>,
    pub spots: Vec<SpotType>,
    pub varps: Vec<VarpType>,
    pub varbits: Vec<VarBitType>,
    pub idks: Vec<IdkType>,
    pub flos: Vec<FloType>,
    frame_delays: OnceLock<Box<[u16]>>,
}

impl Configs {
    /// The type that a loc shows as with these variables. `None` if it shows nothing.
    pub fn shown_loc(&self, id: u16, varps: &[i32]) -> Option<u16> {
        let kind = self.locs.get(id as usize)?;
        if kind.multiloc.is_empty() { Some(id) } else { variant(&self.varbits, varps, kind.multivarbit, kind.multivarp, &kind.multiloc) }
    }

    /// The same for an NPC.
    pub fn shown_npc(&self, id: u16, varps: &[i32]) -> Option<u16> {
        let kind = self.npcs.get(id as usize)?;
        if kind.multinpc.is_empty() { Some(id) } else { variant(&self.varbits, varps, kind.multivarbit, kind.multivarp, &kind.multinpc) }
    }

    /// Cycles that a frame of a sequence shows for, at least 1.
    pub fn delay(&self, seq: &SeqType, index: i32) -> i32 {
        let Some(frame) = usize::try_from(index).ok().and_then(|i| seq.frames.get(i)) else { return 1 };
        let stored = || self.frame_delays.get().and_then(|d| d.get(frame.frame as usize)).copied();
        if frame.delay != 0 { frame.delay } else { stored().unwrap_or(0).max(1) as i32 }
    }

    /// Provides the delays that come with animation files, by frame id. Without them, sequences that
    /// rely on those run faster than they should. Only sessions that are drawn care.
    pub fn set_frame_delays(&self, delays: Box<[u16]>) {
        let _ = self.frame_delays.set(delays);
    }

    pub fn load(config: &JagFile) -> Result<Self, CacheError> {
        let mut objs = load(config)?;
        link_certs(&mut objs);
        Ok(Configs {
            locs: load(config)?,
            npcs: load(config)?,
            objs,
            seqs: load(config)?,
            spots: load(config)?,
            varps: load(config)?,
            varbits: load(config)?,
            idks: load(config)?,
            flos: load(config)?,
            frame_delays: OnceLock::new(),
        })
    }
}
