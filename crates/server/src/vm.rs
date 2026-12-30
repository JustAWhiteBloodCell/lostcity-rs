//! Runs compiled RuneScript.
//!
//! What the language itself needs is here, along with every command that only looks at configs, numbers or
//! text. Commands that touch the world are passed on to a [`Host`].

use crate::{
    op::{self, *},
    script::{Script, Scripts},
    types::{Field, ParamType, Params, Table, Types, Val, kind},
};
use std::{sync::Arc, time::Instant};

/// How many instructions a script may run before it is taken to be stuck.
const LIMIT: u32 = 500_000;
/// How deep procs may call each other.
const DEPTH: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Aborted,
    Running,
    Finished,
    /// Waits on a player's delay.
    Suspended,
    /// Waits for a click on "continue" or an answer.
    PauseButton,
    /// Waits for a number to be typed.
    CountDialog,
    NpcSuspended,
    WorldSuspended,
}

pub type Outcome<T = ()> = Result<T, String>;

pub trait Host: Sized {
    /// What it keeps with each script, such as who the script is about.
    type Context;
    /// Runs a command that is not part of the language.
    fn command(&mut self, op: u16, state: &mut State<Self::Context>) -> Outcome;
}

struct Frame {
    script: Arc<Script>,
    pc: i32,
    ints: Vec<i32>,
    strs: Vec<String>,
}

/// A script on its way: it can stop anywhere and go on later.
pub struct State<C> {
    pub script: Arc<Script>,
    pub status: Status,
    /// The instruction that is running.
    pub pc: i32,
    count: u32,
    frames: Vec<Frame>,
    /// Every call and jump that led here, for error messages.
    trail: Vec<(Arc<Script>, i32)>,
    ints: Vec<i32>,
    strs: Vec<String>,
    int_locals: Vec<i32>,
    str_locals: Vec<String>,
    pages: Vec<Vec<String>>,
    page_anim: i32,
    rows: Option<Rows>,
    timer: Instant,
    pub context: C,
}

/// The rows that a database query found.
struct Rows {
    found: Vec<i32>,
    next: usize,
}

/// Cuts a number down to 32 bits as JavaScript's `| 0` does.
pub fn to_int(v: f64) -> i32 {
    if v.is_finite() { (v.trunc() % 4_294_967_296.0) as i64 as i32 } else { 0 }
}

fn mask(from: i32, to: i32) -> i32 {
    match to.wrapping_sub(from).wrapping_add(1) {
        bits @ 0..=31 => (1i32 << bits).wrapping_sub(1),
        32 => -1,
        _ => 0,
    }
}

fn sine(angle: f64) -> i32 {
    to_int(angle * 16384.0)
}

impl<C> State<C> {
    pub fn new(script: Arc<Script>, args: &[Val], context: C) -> Self {
        let mut state = State {
            status: Status::Running,
            pc: -1,
            count: 0,
            frames: Vec::new(),
            trail: Vec::new(),
            ints: Vec::new(),
            strs: Vec::new(),
            int_locals: Vec::new(),
            str_locals: Vec::new(),
            pages: Vec::new(),
            page_anim: -1,
            rows: None,
            timer: Instant::now(),
            context,
            script,
        };
        for arg in args {
            match arg {
                Val::Int(v) => state.int_locals.push(*v),
                Val::Str(s) => state.str_locals.push(s.clone()),
            }
        }
        // Who queues a script may give it fewer arguments than it takes.
        state.int_locals.resize(state.script.int_locals.max(state.int_locals.len()), 0);
        state.str_locals.resize(state.script.str_locals.max(state.str_locals.len()), String::new());
        state
    }

    /// How many instructions have run so far.
    pub fn count(&self) -> u32 {
        self.count
    }
    /// What the script left behind for whoever called it.
    pub fn results(&self) -> (&[i32], &[String]) {
        (&self.ints, &self.strs)
    }

    /// The operand of the current command: for most, whether it is about the second of two (`.command`).
    pub fn operand(&self) -> i32 {
        self.script.code.get(self.pc as usize).map_or(0, |c| c.1)
    }
    pub fn second(&self) -> bool {
        self.operand() != 0
    }

    pub fn int(&mut self) -> i32 {
        self.ints.pop().unwrap_or(0)
    }
    /// Several numbers, in the order that the script gave them.
    pub fn many<const N: usize>(&mut self) -> [i32; N] {
        let mut out = [0; N];
        out.iter_mut().rev().for_each(|v| *v = self.int());
        out
    }
    pub fn str(&mut self) -> String {
        self.strs.pop().unwrap_or_default()
    }
    pub fn push(&mut self, v: i32) {
        self.ints.push(v);
    }
    pub fn push_bool(&mut self, v: bool) {
        self.ints.push(v as i32);
    }
    pub fn push_str(&mut self, s: impl Into<String>) {
        self.strs.push(s.into());
    }
    pub fn push_val(&mut self, v: Val) {
        match v {
            Val::Int(v) => self.push(v),
            Val::Str(s) => self.push_str(s),
        }
    }
    /// Arguments of the types that the letters stand for. Some of these are not ASCII.
    pub fn args(&mut self, kinds: &str) -> Vec<Val> {
        let mut out: Vec<Val> = kinds.chars().rev().map(|k| if k == kind::STRING as char { Val::Str(self.str()) } else { Val::Int(self.int()) }).collect();
        out.reverse();
        out
    }

    fn enter(&mut self, script: &Arc<Script>) {
        let mut ints = vec![0; script.int_locals.max(script.int_args)];
        ints[..script.int_args].iter_mut().rev().for_each(|v| *v = self.int());
        let mut strs = vec![String::new(); script.str_locals.max(script.str_args)];
        strs[..script.str_args].iter_mut().rev().for_each(|v| *v = self.str());
        (self.script, self.pc, self.int_locals, self.str_locals) = (script.clone(), -1, ints, strs);
    }

    fn call(&mut self, scripts: &Scripts, id: i32) -> Outcome {
        if self.frames.len() >= DEPTH {
            return Err("stack overflow".into());
        }
        let script = scripts.get(id).ok_or_else(|| format!("unable to find proc {id}"))?;
        self.trail.push((self.script.clone(), self.pc));
        let (ints, strs) = (std::mem::take(&mut self.int_locals), std::mem::take(&mut self.str_locals));
        self.frames.push(Frame { script: self.script.clone(), pc: self.pc, ints, strs });
        self.enter(script);
        Ok(())
    }

    fn jump(&mut self, scripts: &Scripts, id: i32) -> Outcome {
        let script = scripts.get(id).ok_or_else(|| format!("unable to find label {id}"))?;
        self.trail.push((self.script.clone(), self.pc));
        self.frames.clear();
        self.enter(script);
        Ok(())
    }

    fn branch(&mut self, when: impl Fn(i32, i32) -> bool, by: i32) {
        let [a, b] = self.many();
        if when(a, b) {
            self.pc = self.pc.saturating_add(by);
        }
    }

    fn describe(&self, problem: String) -> Vec<String> {
        let op = self.script.code.get(self.pc.max(0) as usize).map(|c| c.0);
        let dot = match op {
            Some(PUSH_VARP | POP_VARP | PUSH_VARN | POP_VARN | PUSH_VARBIT | POP_VARBIT) => self.operand() >> 16 & 1 != 0,
            Some(op) => op > POP_ARRAY_INT && self.second(),
            None => false,
        };
        let name = op.map_or(String::new(), op::name);
        let mut lines = vec![format!("script error: {}{name} {problem}", if dot { "." } else { "" })];
        let places = std::iter::once((&self.script, self.pc)).chain(self.trail.iter().rev().map(|(s, pc)| (s, *pc)));
        lines.extend(places.enumerate().map(|(i, (script, pc))| format!("    {}: {} - {}", i + 1, script.name, script.place(pc))));
        lines
    }

    /// Runs until the script ends or has to wait. An error comes with where it happened, line by line.
    pub fn run<H: Host<Context = C>>(&mut self, scripts: &Scripts, types: &Types, host: &mut H) -> Result<Status, Vec<String>> {
        self.status = Status::Running;
        while self.status == Status::Running {
            if let Err(problem) = self.step(scripts, types, host) {
                self.status = Status::Aborted;
                return Err(self.describe(problem));
            }
        }
        Ok(self.status)
    }

    fn step<H: Host<Context = C>>(&mut self, scripts: &Scripts, types: &Types, host: &mut H) -> Outcome {
        if self.count > LIMIT {
            return Err("Too many instructions".into());
        }
        self.count += 1;
        self.pc += 1;
        let Some(&(op, operand)) = usize::try_from(self.pc).ok().and_then(|pc| self.script.code.get(pc)) else {
            return Err(format!("Invalid program counter: {}, max expected: {}", self.pc, self.script.code.len()));
        };
        match op {
            PUSH_CONSTANT_INT => self.push(operand),
            PUSH_CONSTANT_STRING => self.strs.push(self.script.texts[operand as usize].clone()),
            PUSH_INT_LOCAL => self.push(self.int_locals.get(operand as usize).copied().unwrap_or(0)),
            PUSH_STRING_LOCAL => self.strs.push(self.str_locals.get(operand as usize).cloned().unwrap_or_default()),
            POP_INT_LOCAL => {
                let v = self.int();
                *self.int_locals.get_mut(operand as usize).ok_or("no such local")? = v;
            }
            POP_STRING_LOCAL => {
                let v = self.str();
                *self.str_locals.get_mut(operand as usize).ok_or("no such local")? = v;
            }
            BRANCH => self.pc = self.pc.saturating_add(operand),
            BRANCH_NOT => self.branch(|a, b| a != b, operand),
            BRANCH_EQUALS => self.branch(|a, b| a == b, operand),
            BRANCH_LESS_THAN => self.branch(|a, b| a < b, operand),
            BRANCH_GREATER_THAN => self.branch(|a, b| a > b, operand),
            BRANCH_LESS_THAN_OR_EQUALS => self.branch(|a, b| a <= b, operand),
            BRANCH_GREATER_THAN_OR_EQUALS => self.branch(|a, b| a >= b, operand),
            POP_INT_DISCARD => drop(self.int()),
            POP_STRING_DISCARD => drop(self.str()),
            JOIN_STRING => {
                let from = self.strs.len().saturating_sub(operand as usize);
                let joined = self.strs[from..].concat();
                self.strs.truncate(from);
                self.strs.push(joined);
            }
            RETURN => match self.frames.pop() {
                None => self.status = Status::Finished,
                Some(f) => {
                    self.trail.pop();
                    (self.script, self.pc, self.int_locals, self.str_locals) = (f.script, f.pc, f.ints, f.strs);
                }
            },
            GOSUB => {
                let id = self.int();
                self.call(scripts, id)?;
            }
            GOSUB_WITH_PARAMS => self.call(scripts, operand)?,
            JUMP => {
                let id = self.int();
                self.jump(scripts, id)?;
            }
            JUMP_WITH_PARAMS => self.jump(scripts, operand)?,
            SWITCH => {
                let key = self.int();
                let to = self.script.switches.get(operand as usize).and_then(|s| s.get(&key)).copied().unwrap_or(0);
                self.pc = self.pc.saturating_add(to);
            }
            DEFINE_ARRAY | PUSH_ARRAY_INT | POP_ARRAY_INT => return Err("arrays are not supported".into()),
            ADD..=DATE_RUNEDAY => self.number(op),
            APPEND_NUM..=SPLIT_PAGECOUNT if op != TEXT_GENDER => self.text(op, types)?,
            NC_CATEGORY..=NC_VISLEVEL | LC_CATEGORY..=LC_WIDTH | OC_CATEGORY..=OC_WEIGHT | ENUM | ENUM_GETOUTPUTCOUNT | STRUCT_PARAM => self.config(op, types)?,
            DB_FIND_WITH_COUNT..=DB_LISTALL => self.database(op, types)?,
            ERROR => return Err(self.str()),
            CONSOLE => println!("{}", self.str()),
            TIMESPENT => self.timer = Instant::now(),
            GETTIMESPENT => {
                let spent = self.timer.elapsed();
                let v = if self.int() == 1 { spent.as_micros() } else { spent.as_millis() };
                self.push(v as i32);
            }
            _ => host.command(op, self)?,
        }
        Ok(())
    }

    fn number(&mut self, op: u16) {
        // Where the original would leave the range of 32 bits it counts in floating point, so this does too.
        let v = match op {
            BITCOUNT => self.int().count_ones() as i32,
            ABS => self.int().wrapping_abs(),
            RANDOM => to_int(fastrand::f64() * self.int() as f64),
            RANDOMINC => to_int(fastrand::f64() * (self.int() as f64 + 1.0)),
            SIN_DEG => sine((f64::from(self.int() & 0x3fff) * 3.834951969714103e-4).sin()),
            COS_DEG => sine((f64::from(self.int() & 0x3fff) * 3.834951969714103e-4).cos()),
            DATE_MINUTES | DATE_RUNEDAY => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                if op == DATE_MINUTES { (now / 60) as i32 } else { (now / 86400) as i32 - 11745 }
            }
            INTERPOLATE => {
                let [y0, y1, x0, x1, x] = self.many().map(f64::from);
                to_int(((y1 - y0) / (x1 - x0)).floor() * (x - x0) + y0)
            }
            SCALE => {
                let [a, b, c] = self.many().map(f64::from);
                to_int(a * c / b)
            }
            SETBIT_RANGE => {
                let [v, from, to] = self.many();
                v | mask(from, to).wrapping_shl(from as u32)
            }
            CLEARBIT_RANGE => {
                let [v, from, to] = self.many();
                v & !mask(from, to).wrapping_shl(from as u32)
            }
            GETBIT_RANGE => {
                let [v, from, to] = self.many();
                let up = 31i32.wrapping_sub(to);
                (v.wrapping_shl(up as u32) as u32).wrapping_shr(from.wrapping_add(up) as u32) as i32
            }
            SETBIT_RANGE_TOINT => {
                let [v, new, from, to] = self.many();
                let mask = mask(from, to);
                v & !mask.wrapping_shl(from as u32) | new.min(mask).wrapping_shl(from as u32)
            }
            _ => {
                let [a, b] = self.many();
                let bit = 1i32.wrapping_shl(b as u32);
                let (fa, fb) = (f64::from(a), f64::from(b));
                match op {
                    ADD => a.wrapping_add(b),
                    SUB => a.wrapping_sub(b),
                    MULTIPLY => to_int(fa * fb),
                    DIVIDE => to_int(fa / fb),
                    MODULO => a.checked_rem(b).unwrap_or(0),
                    ADDPERCENT => to_int(fa * fb / 100.0 + fa),
                    SETBIT => a | bit,
                    CLEARBIT => a & !bit,
                    TESTBIT => (a & bit != 0) as i32,
                    TOGGLEBIT => a ^ bit,
                    AND => a & b,
                    OR => a | b,
                    MIN => a.min(b),
                    MAX => a.max(b),
                    POW => to_int(fa.powf(fb)),
                    INVPOW if a == 0 || b == 0 => 0,
                    INVPOW => to_int(match b {
                        1 => fa,
                        2 => fa.sqrt(),
                        3 => fa.cbrt(),
                        4 => fa.sqrt().sqrt(),
                        _ => fa.powf(1.0 / fb),
                    }),
                    // atan2_deg(x, y)
                    _ => (fb.atan2(fa) * 2607.5945876176133 + 0.5).floor() as i32 & 0x3fff,
                }
            }
        };
        self.push(v);
    }

    fn text(&mut self, op: u16, types: &Types) -> Outcome {
        match op {
            APPEND_NUM => {
                let (s, v) = (self.str(), self.int());
                self.push_str(format!("{s}{v}"));
            }
            APPEND_SIGNNUM => {
                let (s, v) = (self.str(), self.int());
                self.push_str(format!("{s}{v:+}"));
            }
            APPEND => {
                let b = self.str();
                let a = self.str();
                self.strs.push(a + &b);
            }
            LOWERCASE => {
                let s = self.str().to_lowercase();
                self.strs.push(s);
            }
            TOSTRING => {
                let v = self.int();
                self.push_str(v.to_string());
            }
            COMPARE => {
                let (b, a) = (self.str(), self.str());
                let differ = a.chars().zip(b.chars()).find(|(a, b)| a != b);
                self.push(differ.map_or_else(|| a.chars().count() as i32 - b.chars().count() as i32, |(a, b)| a as i32 - b as i32));
            }
            TEXT_SWITCH => {
                let (b, a, first) = (self.str(), self.str(), self.int() == 1);
                self.strs.push(if first { a } else { b });
            }
            APPEND_CHAR => {
                let (mut s, c) = (self.str(), self.int());
                s.push(char::from_u32(c as u32 & 0xffff).unwrap_or('?'));
                self.strs.push(s);
            }
            STRING_LENGTH => {
                let v = self.str().chars().count();
                self.push(v as i32);
            }
            SUBSTRING => {
                let (s, [a, b]) = (self.str(), self.many());
                let (from, to) = (a.min(b).max(0) as usize, a.max(b).max(0) as usize);
                self.strs.push(s.chars().take(to).skip(from).collect());
            }
            STRING_INDEXOF_CHAR => {
                let (s, c) = (self.str(), self.int());
                self.push(s.chars().position(|at| at as i32 == c & 0xffff).map_or(-1, |at| at as i32));
            }
            STRING_INDEXOF_STRING => {
                let (s, part) = (self.str(), self.str());
                self.push(s.find(&part).map_or(-1, |at| s[..at].chars().count() as i32));
            }
            SPLIT_INIT => {
                let ([width, lines, font], s) = (self.many(), self.str());
                let font = usize::try_from(font).ok().and_then(|f| types.fonts.get(f)).ok_or_else(|| invalid("Font", font))?;
                // Talk may start with the way that the head moves, as `<p,happy>`.
                let (anim, s) = match s.strip_prefix("<p,").and_then(|s| s.split_once('>')) {
                    Some((name, rest)) => (types.mesanims.id(name).unwrap_or(-1), rest),
                    None => (-1, s.as_str()),
                };
                self.page_anim = anim;
                self.pages = font.split(s, width).chunks(lines.max(1) as usize).map(<[String]>::to_vec).collect();
            }
            SPLIT_PAGECOUNT => self.push(self.pages.len() as i32),
            _ => {
                let line = if op == SPLIT_GET { self.int() } else { 0 };
                let page = self.int();
                let lines = usize::try_from(page).ok().and_then(|p| self.pages.get(p)).ok_or_else(|| format!("there is no page {page}"))?;
                match op {
                    SPLIT_GET => {
                        let text = usize::try_from(line).ok().and_then(|l| lines.get(l)).cloned();
                        self.strs.push(text.unwrap_or_default());
                    }
                    SPLIT_LINECOUNT => self.push(lines.len() as i32),
                    _ => {
                        let anim = types.mesanims.get(self.page_anim).map_or(-1, |m| m.len.get(lines.len() - 1).copied().unwrap_or(0));
                        self.push(anim);
                    }
                }
            }
        }
        Ok(())
    }

    fn config(&mut self, op: u16, types: &Types) -> Outcome {
        /// The name that players see, or else the one in the configs.
        fn shown(name: &Option<String>, debug: &str) -> String {
            name.clone().unwrap_or_else(|| debug.into())
        }
        let text = |s: &Option<String>| s.clone().unwrap_or_else(|| "null".into());
        if op == ENUM {
            let [input, output, id, key] = self.many();
            let e = valid(&types.enums, id, "Enum")?;
            if (i32::from(e.input), i32::from(e.output)) != (input, output) {
                let name = types.enums.name(id);
                return Err(format!("Type validation error: {name} key: {key}. Expected input: {input} got: {}. Expected output: {output} got: {}", e.input, e.output));
            }
            self.push_val(e.get(key));
            return Ok(());
        }
        let second = matches!(op, NC_PARAM | LC_PARAM | OC_PARAM | STRUCT_PARAM | NC_OP).then(|| self.int()).unwrap_or(0);
        let id = self.int();
        match op {
            ENUM_GETOUTPUTCOUNT => self.push(valid(&types.enums, id, "Enum")?.values.len() as i32),
            STRUCT_PARAM => self.param(types, second, &valid(&types.structs, id, "Struct")?.params)?,
            NC_CATEGORY..=NC_VISLEVEL => {
                let npc = valid(&types.npcs, id, "Npc")?;
                match op {
                    NC_CATEGORY => self.push(npc.category),
                    NC_DEBUGNAME => self.push_str(types.npcs.name(id)),
                    NC_DESC => self.push_str(text(&npc.desc)),
                    NC_NAME => self.push_str(shown(&npc.name, types.npcs.name(id))),
                    NC_OP => {
                        not_null(second)?;
                        let name = usize::try_from(second - 1).ok().and_then(|i| npc.ops.get(i)).cloned().flatten();
                        self.strs.push(name.unwrap_or_default());
                    }
                    NC_PARAM => self.param(types, second, &npc.params)?,
                    NC_SIZE => self.push(npc.size),
                    _ => self.push(npc.vislevel),
                }
            }
            LC_CATEGORY..=LC_WIDTH => {
                let loc = valid(&types.locs, id, "Loc")?;
                match op {
                    LC_CATEGORY => self.push(loc.category),
                    LC_DEBUGNAME => self.push_str(types.locs.name(id)),
                    LC_DESC => self.push_str(text(&loc.desc)),
                    LC_LENGTH => self.push(loc.length),
                    LC_NAME => self.push_str(shown(&loc.name, types.locs.name(id))),
                    LC_PARAM => self.param(types, second, &loc.params)?,
                    LC_WIDTH => self.push(loc.width),
                    _ => return Err("is not implemented".into()),
                }
            }
            _ => {
                let obj = valid(&types.objs, id, "Obj")?;
                match op {
                    OC_CATEGORY => self.push(obj.category),
                    OC_CERT => self.push(if obj.certtemplate == -1 && obj.certlink >= 0 { obj.certlink } else { id }),
                    OC_UNCERT => self.push(if obj.certtemplate >= 0 && obj.certlink >= 0 { obj.certlink } else { id }),
                    OC_COST => self.push(obj.cost),
                    OC_DEBUGNAME => self.push_str(types.objs.name(id)),
                    OC_DESC => self.push_str(text(&obj.desc)),
                    OC_MEMBERS => self.push_bool(obj.members),
                    OC_NAME => self.push_str(shown(&obj.name, types.objs.name(id))),
                    OC_PARAM => self.param(types, second, &obj.params)?,
                    OC_STACKABLE => self.push_bool(obj.stackable),
                    OC_TRADEABLE => self.push_bool(obj.tradeable),
                    OC_WEARPOS => self.push(obj.wearpos),
                    OC_WEARPOS2 => self.push(obj.wearpos2),
                    OC_WEARPOS3 => self.push(obj.wearpos3),
                    OC_WEIGHT => self.push(obj.weight),
                    _ => return Err("is not implemented".into()),
                }
            }
        }
        Ok(())
    }

    /// Pushes what something has for a param.
    pub fn param(&mut self, types: &Types, id: i32, of: &Params) -> Outcome {
        let param: &ParamType = valid(&types.params, id, "Param")?;
        self.push_val(param.of(id, of));
        Ok(())
    }

    fn database(&mut self, op: u16, types: &Types) -> Outcome {
        let count = matches!(op, DB_FIND_WITH_COUNT | DB_FIND_REFINE_WITH_COUNT | DB_LISTALL_WITH_COUNT);
        match op {
            DB_FIND | DB_FIND_WITH_COUNT | DB_FIND_REFINE | DB_FIND_REFINE_WITH_COUNT => {
                let query = if self.int() == 2 { Val::Str(self.str()) } else { Val::Int(self.int()) };
                let field = Field(self.int());
                let mut found = types.db.find(field, &query).unwrap_or(&[]).to_vec();
                if matches!(op, DB_FIND | DB_FIND_WITH_COUNT) {
                    valid(&types.dbtables, field.table(), "Dbtable")?;
                } else {
                    let before = self.rows.take().map(|r| r.found).unwrap_or_default();
                    found = before.into_iter().filter(|row| found.contains(row)).collect();
                }
                if count {
                    self.push(found.len() as i32);
                }
                self.rows = Some(Rows { found, next: 0 });
            }
            DB_LISTALL | DB_LISTALL_WITH_COUNT => {
                let table = self.int();
                valid(&types.dbtables, table, "Dbtable")?;
                let found: Vec<i32> = types.dbrows.iter().filter(|(_, r)| r.table == table).map(|(id, _)| id).collect();
                if count {
                    self.push(found.len() as i32);
                }
                self.rows = Some(Rows { found, next: 0 });
            }
            DB_FINDNEXT => {
                let rows = self.rows.as_mut().ok_or("No table selected")?;
                let row = rows.found.get(rows.next).copied();
                rows.next += row.is_some() as usize;
                self.push(row.unwrap_or(-1));
            }
            DB_FINDBYINDEX => {
                let index = self.int();
                let rows = self.rows.as_ref().ok_or("No table selected")?;
                let row = usize::try_from(index).ok().and_then(|i| rows.found.get(i)).copied();
                self.push(row.unwrap_or(-1));
            }
            DB_GETROWTABLE => {
                let row = self.int();
                self.push(valid(&types.dbrows, row, "Dbrow")?.table);
            }
            _ => {
                let index = if op == DB_GETFIELD { self.int() } else { 0 };
                let (field, row) = (Field(self.int()), self.int());
                let row = valid(&types.dbrows, row, "Dbrow")?;
                let column = valid(&types.dbtables, field.table(), "Dbtable")?.get(field.column())?;
                let size = column.kinds.len();
                let held = row.columns.get(field.column()).filter(|_| row.table == field.table()).map(|c| &c.1[..]);
                if op == DB_GETFIELDCOUNT {
                    self.push(held.map_or(0, |v| v.len() / size.max(1)) as i32);
                    return Ok(());
                }
                let values = usize::try_from(index).ok().and_then(|i| held?.chunks(size.max(1)).nth(i)).map_or_else(|| column.blank(), <[Val]>::to_vec);
                match field.part() as usize {
                    0 => values.into_iter().for_each(|v| self.push_val(v)),
                    part => {
                        let value = values.into_iter().nth(part - 1);
                        self.push_val(value.ok_or_else(|| format!("Tuple index out-of-bounds. Requested: {}, Max: {size}", part - 1))?);
                    }
                }
            }
        }
        Ok(())
    }
}

fn invalid(what: &str, id: i32) -> String {
    format!("An input for a {what} type was not valid to use. Input was {id}.")
}

/// The config that a script gave the number of.
pub fn valid<'a, T>(table: &'a Table<T>, id: i32, what: &str) -> Outcome<&'a T> {
    table.get(id).ok_or_else(|| invalid(what, id))
}

pub fn not_null(v: i32) -> Outcome<i32> {
    if v == -1 { Err("An input number was null(-1).".into()) } else { Ok(v) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_of_types() {
        let mut state = State::new(Arc::default(), &[], ());
        state.push(7);
        state.push(8);
        state.push_str("leather");
        state.push(9);
        // The letter for rows of the database takes two bytes, but is one argument.
        let args = state.args("\u{d0}si");
        assert!(matches!(&args[..], [Val::Int(8), Val::Str(s), Val::Int(9)] if s == "leather"), "{args:?}");
        assert_eq!(state.int(), 7);
    }
}
