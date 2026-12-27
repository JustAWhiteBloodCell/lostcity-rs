//! Finds things by name without looking at everything.
//!
//! Names belong to types, of which there are thousands but which never change, so a pattern is matched
//! against them once. Locs hardly change either: they are indexed by type, once for every session in
//! the same place. What is left to do for a search is to look at the few that match.

use crate::bus::Bus;
use lc_cache::{Scene, config::Configs};
use lc_client::{Game, PlacedLoc};
use mlua::{ChunkMode, Function, Lua};
use regex_lite::{Regex, RegexBuilder};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Weak},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Loc,
    Npc,
    Obj,
}

/// How to compare names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Pattern {
    pub text: String,
    /// Upper and lower case differ.
    pub exact_case: bool,
    /// Not a regular expression.
    pub literal: bool,
}

impl Pattern {
    pub fn compile(&self) -> Result<Regex, String> {
        let text = if self.literal { regex_lite::escape(&self.text) } else { self.text.clone() };
        RegexBuilder::new(&text).case_insensitive(!self.exact_case).build().map_err(|e| format!("pattern '{}': {e}", self.text))
    }

    /// The same characters without special meaning, for names such as "Cake (1/3)".
    pub fn literally(&self) -> Option<Pattern> {
        let special = self.text.contains(|c| ".*+?^${}()|[]\\".contains(c));
        (special && !self.literal).then(|| Pattern { literal: true, ..self.clone() })
    }
}

/// An option that something has to offer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Choice {
    Any,
    /// Counted from 1.
    Number(usize),
    Named(Pattern),
}

/// Types that match, in order.
pub type Ids = Rc<[u16]>;

/// What to look for. Making one costs a look at every type, using it does not.
#[derive(Debug, Clone)]
pub struct Query {
    pub ids: Ids,
    /// For when nothing is found: those that have the name if it is not a regular expression after all.
    pub literal: Option<Ids>,
}

pub fn is_shown(option: &str) -> bool {
    !option.eq_ignore_ascii_case("hidden")
}

/// What random events put in the place of rocks, chests, trees and fishing spots to harm those who go on.
/// Nobody wants to find them.
fn is_trap(kind: Kind, id: u16) -> bool {
    match kind {
        Kind::Loc => (2119..=2141).contains(&id),
        Kind::Npc => matches!(id, 403..=406 | 444..=452),
        Kind::Obj => false,
    }
}

/// Patterns to remember. Scripts use a handful each.
const PATTERNS: usize = 2048;
/// With more types than this, going through all locs is no slower.
const FEW: usize = 64;

/// The locs of a scene, for one session or many.
struct LocIndex {
    /// Level, type and place in the scene's list, sorted.
    by_type: Vec<(u8, u16, u32)>,
    /// Those that look different depending on the player.
    changing: Vec<u32>,
}

impl LocIndex {
    fn new(scene: &Scene, config: &Configs) -> Self {
        let all = || scene.locs().iter().zip(0u32..);
        let mut by_type: Vec<_> = all().map(|(l, i)| (l.level, l.id, i)).collect();
        by_type.sort_unstable();
        let varies = |id: u16| config.locs.get(id as usize).is_some_and(|k| !k.multiloc.is_empty());
        LocIndex { by_type, changing: all().filter(|(l, _)| varies(l.id)).map(|(_, i)| i).collect() }
    }

    fn of_type(&self, level: u8, id: u16) -> impl Iterator<Item = u32> {
        let start = self.by_type.partition_point(|&(l, t, _)| (l, t) < (level, id));
        self.by_type[start..].iter().take_while(move |&&(l, t, _)| (l, t) == (level, id)).map(|&(_, _, i)| i)
    }
}

/// What a world, and whoever runs the bots, ask of scripts.
#[derive(Debug, Clone)]
pub struct Rules {
    /// Milliseconds of a game tick.
    pub tick: u32,
    /// How long a script may run before it waits. Others wait for it.
    pub patience: Duration,
    /// Bytes that one script may use.
    pub memory: usize,
    /// Trades are gifts of the one who starts them, except with the character of this name.
    pub dealer: Option<String>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { tick: 600, patience: Duration::from_secs(1), memory: 128 << 20, dealer: None }
    }
}

/// What the scripts of all sessions share: indexes, and ways to talk.
#[derive(Default)]
pub struct Shared {
    pub(crate) bus: Rc<Bus>,
    pub rules: Rules,
    types: RefCell<HashMap<(Kind, Pattern, Choice), Ids>>,
    compiled: RefCell<HashMap<Pattern, Rc<Regex>>>,
    /// Our own Lua code, compiled.
    chunks: RefCell<HashMap<&'static str, Rc<[u8]>>>,
    scenes: RefCell<Vec<(Weak<Scene>, Rc<LocIndex>)>>,
}

impl Shared {
    pub fn new(rules: Rules) -> Self {
        Shared { rules, ..Shared::default() }
    }

    /// Loads our own Lua code. Parsing it takes much longer than all else that a new bot needs, so that
    /// is done once. What only helps to find mistakes in it is left out, as every bot has a copy.
    pub(crate) fn chunk(&self, lua: &Lua, name: &'static str, source: &str) -> mlua::Result<Function> {
        let known = self.chunks.borrow().get(name).cloned();
        let compiled = match known {
            Some(compiled) => compiled,
            None => {
                let source = lua.load(source).set_name(format!("@{name}")).into_function()?;
                let compiled: Rc<[u8]> = source.dump(!cfg!(debug_assertions)).into();
                self.chunks.borrow_mut().insert(name, compiled.clone());
                compiled
            }
        };
        lua.load(&compiled[..]).set_mode(ChunkMode::Binary).into_function()
    }

    /// Compiling a pattern costs far more than using it.
    pub fn regex(&self, pattern: &Pattern) -> Result<Rc<Regex>, String> {
        if let Some(regex) = self.compiled.borrow().get(pattern) {
            return Ok(regex.clone());
        }
        let regex = Rc::new(pattern.compile()?);
        let mut compiled = self.compiled.borrow_mut();
        if compiled.len() >= PATTERNS {
            compiled.clear();
        }
        compiled.insert(pattern.clone(), regex.clone());
        Ok(regex)
    }

    /// Whether a text matches, as a regular expression or as it is.
    pub fn matches(&self, pattern: &Pattern, text: &str) -> Result<bool, String> {
        Ok(self.regex(pattern)?.is_match(text) || pattern.literally().map(|l| self.regex(&l)).transpose()?.is_some_and(|l| l.is_match(text)))
    }

    /// Finds the types that have a matching name, or any name, and offer an option.
    pub fn query(&self, config: &Configs, kind: Kind, name: Option<Pattern>, option: &Choice) -> Result<Query, String> {
        let name = name.unwrap_or(Pattern { text: String::new(), exact_case: false, literal: false });
        let literal = name.literally().map(|l| self.types(config, kind, l, option)).transpose()?;
        Ok(Query { ids: self.types(config, kind, name, option)?, literal })
    }

    fn types(&self, config: &Configs, kind: Kind, name: Pattern, option: &Choice) -> Result<Ids, String> {
        type Type<'a> = (Option<&'a str>, &'a [Option<Box<str>>]);
        let key = (kind, name, option.clone());
        if let Some(ids) = self.types.borrow().get(&key) {
            return Ok(ids.clone());
        }
        let regex = self.regex(&key.1)?;
        let (choice, literal) = match option {
            Choice::Named(p) => (Some(self.regex(p)?), p.literally().map(|l| self.regex(&l)).transpose()?),
            _ => (None, None),
        };
        let offers = |ops: &[Option<Box<str>>]| {
            let named = |text: &str| [&choice, &literal].into_iter().flatten().any(|r| r.is_match(text));
            match option {
                Choice::Any => true,
                Choice::Number(n) => n.checked_sub(1).and_then(|i| ops.get(i)?.as_deref()).is_some_and(is_shown),
                Choice::Named(_) => ops.iter().flatten().any(|op| is_shown(op) && named(op)),
            }
        };
        let pick = |types: &mut dyn Iterator<Item = Type>| -> Ids {
            types.zip(0u16..).filter(|((name, ops), _)| name.is_some_and(|n| regex.is_match(n)) && offers(ops)).map(|(_, id)| id).filter(|&id| !is_trap(kind, id)).collect()
        };
        let ids = match kind {
            Kind::Loc => pick(&mut config.locs.iter().map(|k| (k.name.as_deref(), &k.op[..]))),
            Kind::Npc => pick(&mut config.npcs.iter().map(|k| (k.name.as_deref(), &k.op[..]))),
            Kind::Obj => pick(&mut config.objs.iter().map(|k| (k.name.as_deref(), &k.op[..]))),
        };
        let mut types = self.types.borrow_mut();
        if types.len() >= PATTERNS {
            types.clear();
        }
        types.insert(key, ids.clone());
        Ok(ids)
    }

    fn locs(&self, scene: &Arc<Scene>, config: &Configs) -> Rc<LocIndex> {
        let mut scenes = self.scenes.borrow_mut();
        if let Some((_, index)) = scenes.iter().find(|(s, _)| std::ptr::eq(s.as_ptr(), Arc::as_ptr(scene))) {
            return index.clone();
        }
        scenes.retain(|(s, _)| s.strong_count() > 0);
        let index = Rc::new(LocIndex::new(scene, config));
        scenes.push((Arc::downgrade(scene), index.clone()));
        index
    }

    /// Locs on the player's level that show as one of some types, with the type that each shows as.
    pub fn find_locs(&self, game: &Game, config: &Configs, ids: &[u16]) -> Vec<(PlacedLoc, u16)> {
        let Some(scene) = &game.scene else { return Vec::new() };
        let shown = |id: u16| game.shown_loc(id, config).filter(|id| ids.binary_search(id).is_ok());
        if ids.len() > FEW {
            return game.locs().filter_map(|l| Some((l, shown(l.id)?))).collect();
        }
        let index = self.locs(scene, config);
        // Those that change are looked at anyway.
        let steady = ids.iter().filter(|&&id| config.locs.get(id as usize).is_some_and(|k| k.multiloc.is_empty()));
        let plain = steady.flat_map(|&id| index.of_type(game.level, id));
        let candidates = plain.chain(index.changing.iter().copied()).filter_map(|i| scene.locs().get(i as usize)).filter(|l| l.level == game.level);
        let (bx, bz) = game.base;
        let on_map = candidates.map(|l| PlacedLoc { id: l.id, level: l.level, x: l.x as i32 + bx, z: l.z as i32 + bz, shape: l.shape, angle: l.angle });
        let changes = || game.loc_changes.iter().filter(|c| c.is_applied() && c.level == game.level);
        let layer = |l: &PlacedLoc| lc_cache::Layer::of_shape(l.shape);
        let same = on_map.filter(|l| !changes().any(|c| (c.x, c.z, c.layer) == (l.x, l.z, layer(l))));
        let new = changes().filter_map(|c| game.loc_at(c.level, c.x, c.z, c.layer));
        same.chain(new).filter_map(|l| Some((l, shown(l.id)?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(text: &str) -> Pattern {
        Pattern { text: text.into(), exact_case: false, literal: false }
    }

    #[test]
    fn patterns_are_regular_expressions() {
        assert!(pattern("^oak").compile().unwrap().is_match("Oak tree"));
        assert!(!pattern("Cake (1/3)").compile().unwrap().is_match("Cake (1/3)"));
        assert!(pattern("Cake (1/3)").literally().unwrap().compile().unwrap().is_match("cake (1/3)"));
        assert_eq!(pattern("cake").literally(), None);
        assert!(pattern("(").compile().is_err());
        assert!(!Pattern { exact_case: true, ..pattern("oak") }.compile().unwrap().is_match("Oak"));
    }
}
