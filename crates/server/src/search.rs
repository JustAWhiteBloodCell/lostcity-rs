//! Looking around: who and what is near some tile.

use crate::{
    arena::Id,
    coord::{self, Coord, zone_index},
    route::Area,
    types::Vis,
    walker::Target,
    world::{Filter, Search, World},
};

impl Filter {
    pub fn new(at: Coord, distance: i32, vis: Vis) -> Self {
        Filter { at, distance, vis, kind: -1, category: -1, attackable: false }
    }
    /// All of one zone.
    pub fn zone(at: Coord) -> Self {
        Self::new(at, -1, Vis::Off)
    }
}

/// One kind of thing that can be searched for.
pub trait Findable: Sized {
    fn target(id: Id<Self>) -> Target;
    /// The things in a zone, starting with the one that came last.
    fn in_zone(world: &World, zone: u32, out: &mut Vec<Id<Self>>);
}

impl Findable for crate::player::Player {
    fn target(id: Id<Self>) -> Target {
        Target::Player(id)
    }
    fn in_zone(world: &World, zone: u32, out: &mut Vec<Id<Self>>) {
        let Some(zone) = world.ground.zone(zone) else { return };
        out.extend(zone.players.iter().rev().filter_map(|&slot| world.player_in(slot)));
    }
}
impl Findable for crate::npc::Npc {
    fn target(id: Id<Self>) -> Target {
        Target::Npc(id)
    }
    fn in_zone(world: &World, zone: u32, out: &mut Vec<Id<Self>>) {
        let Some(zone) = world.ground.zone(zone) else { return };
        out.extend(zone.npcs.iter().rev().filter_map(|&nid| world.npc_in(nid)));
    }
}
impl Findable for crate::ground::Loc {
    fn target(id: Id<Self>) -> Target {
        Target::Loc(id)
    }
    fn in_zone(world: &World, zone: u32, out: &mut Vec<Id<Self>>) {
        out.extend(world.ground.locs_in(zone).rev());
    }
}
impl Findable for crate::ground::Obj {
    fn target(id: Id<Self>) -> Target {
        Target::Obj(id)
    }
    fn in_zone(world: &World, zone: u32, out: &mut Vec<Id<Self>>) {
        out.extend(world.ground.objs_in(zone).rev());
    }
}

impl World {
    /// Starts to look for things. Whether each one fits is only checked when its turn comes.
    pub fn search<T: Findable>(&self, filter: Filter) -> Search<Id<T>> {
        let mut found = Vec::new();
        let at = filter.at;
        if filter.distance < 0 {
            T::in_zone(self, at.zone(), &mut found);
        } else {
            let radius = 1 + filter.distance / 8;
            let (x, z) = (at.x >> 3, at.z >> 3);
            for x in (x - radius..=x + radius).rev() {
                for z in (z - radius..=z + radius).rev() {
                    T::in_zone(self, zone_index(x << 3, z << 3, at.level), &mut found);
                }
            }
        }
        Search { tick: self.tick, found: found.into(), filter }
    }

    pub fn search_next<T: Findable>(&self, search: &mut Search<Id<T>>) -> Result<Option<Id<T>>, String> {
        while let Some(id) = search.found.pop_front() {
            let target = T::target(id);
            if !self.is_valid(target, None) {
                continue;
            }
            if self.tick > search.tick {
                return Err("tried to use an old iterator. Create a new iterator instead.".into());
            }
            if self.fits(target, &search.filter) {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    pub fn search_all<T: Findable>(&self, filter: Filter) -> Vec<Id<T>> {
        let mut search = self.search(filter);
        std::iter::from_fn(|| self.search_next(&mut search).ok().flatten()).collect()
    }

    fn fits(&self, target: Target, f: &Filter) -> bool {
        if f.distance < 0 {
            return true;
        }
        if f.kind != -1 && self.kind_of(target) != f.kind || f.category != -1 && self.category_of(target) != f.category {
            return false;
        }
        if f.attackable && self.types.npcs.at(self.kind_of(target)).ops[1].is_none() {
            return false;
        }
        let it = self.spot(target).area;
        if coord::distance(f.at.x, f.at.z, it.x, it.z) > f.distance {
            return false;
        }
        let (mut from, mut to) = (Area::tile(f.at.x, f.at.z), Area::tile(it.x, it.z));
        if matches!(target, Target::Player(_)) {
            std::mem::swap(&mut from, &mut to);
        }
        match f.vis {
            Vis::Off => true,
            Vis::Sight => self.ground.collision.line_of_sight(f.at.level, from, to, 0),
            Vis::Walk => self.ground.collision.line_of_walk(f.at.level, from, to),
        }
    }

    /// The one closest to the middle of a search. Of several, the last.
    pub fn closest<T: Findable>(&self, filter: Filter) -> Option<Id<T>> {
        let mut best = (i32::MAX, None);
        for id in self.search_all::<T>(filter) {
            let it = self.spot(T::target(id)).area;
            let (dx, dz) = (it.x - filter.at.x, it.z - filter.at.z);
            let distance = dx * dx + dz * dz;
            if distance <= best.0 {
                best = (distance, Some(id));
            }
        }
        best.1
    }
}
