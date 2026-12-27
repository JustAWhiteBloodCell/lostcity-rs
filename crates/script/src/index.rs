//! Finds things by name without looking at everything.
//!
//! Names belong to types, of which there are thousands but which never change, so a pattern is matched
//! against them once. Locs hardly change either: they are indexed by type, once for every session in
//! the same place. What is left to do for a search is to look at the few that match.

use crate::bus::Bus;
use lc_cache::{Scene, config::Configs};
use lc_client::{Game, PlacedLoc};
use regex_lite::{Regex, RegexBuilder};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Weak},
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

/// Types whose name matches, in order.
pub type Ids = Rc<[u16]>;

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

/// What the scripts of all sessions share: indexes, and ways to talk.
#[derive(Default)]
pub struct Shared {
    pub(crate) bus: Bus,
    names: RefCell<HashMap<(Kind, Pattern), Ids>>,
    compiled: RefCell<HashMap<Pattern, Rc<Regex>>>,
    scenes: RefCell<Vec<(Weak<Scene>, Rc<LocIndex>)>>,
}

impl Shared {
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

    /// Types with a matching name.
    pub fn matching(&self, config: &Configs, kind: Kind, pattern: &Pattern) -> Result<Ids, String> {
        let key = (kind, pattern.clone());
        if let Some(ids) = self.names.borrow().get(&key) {
            return Ok(ids.clone());
        }
        let regex = self.regex(pattern)?;
        let pick = |names: &mut dyn Iterator<Item = Option<&str>>| -> Ids {
            names.zip(0u16..).filter(|(name, _)| name.is_some_and(|n| regex.is_match(n))).map(|(_, id)| id).collect()
        };
        let ids = match kind {
            Kind::Loc => pick(&mut config.locs.iter().map(|k| k.name.as_deref())),
            Kind::Npc => pick(&mut config.npcs.iter().map(|k| k.name.as_deref())),
            Kind::Obj => pick(&mut config.objs.iter().map(|k| k.name.as_deref())),
        };
        let mut names = self.names.borrow_mut();
        if names.len() >= PATTERNS {
            names.clear();
        }
        names.insert(key, ids.clone());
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
        let plain = ids.iter().flat_map(|&id| index.of_type(game.level, id));
        let candidates = plain.chain(index.changing.iter().copied()).filter_map(|i| scene.locs().get(i as usize)).filter(|l| l.level == game.level);
        let (bx, bz) = game.base;
        let on_map = candidates.map(|l| PlacedLoc { id: l.id, level: l.level, x: l.x as i32 + bx, z: l.z as i32 + bz, shape: l.shape, angle: l.angle });
        let changes = || game.loc_changes.iter().filter(|c| c.is_applied() && c.level == game.level);
        let layer = |l: &PlacedLoc| lc_cache::Layer::of_shape(l.shape);
        let same = on_map.filter(|l| !changes().any(|c| (c.x, c.z, c.layer) == (l.x, l.z, layer(l))));
        let new = changes().filter_map(|c| game.loc_at(c.level, c.x, c.z, c.layer));
        let mut found: Vec<_> = same.chain(new).filter_map(|l| Some((l, shown(l.id)?))).collect();
        found.sort_unstable_by_key(|(l, _)| (l.x, l.z, l.shape, l.id));
        found.dedup();
        found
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
