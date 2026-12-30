//! Commands about the world as a whole and places in it.

use super::{check, coord, within};
use crate::{
    coord::{Coord, distance, pack, zone_index},
    ground::Shot,
    op::*,
    route::{Area, Layer, flag, shape_layer},
    vm::{Outcome, Status, valid},
    world::{Run, World},
};

impl World {
    fn sees(&self, from: Coord, to: Coord, walk: bool) -> bool {
        let (a, b) = (Area::tile(from.x, from.z), Area::tile(to.x, to.z));
        if walk { self.ground.collision.line_of_walk(from.level, a, b) } else { self.ground.collision.line_of_sight(from.level, a, b, 0) }
    }
    /// Whether members only can go there, in a world without them.
    fn is_closed(&self, x: i32, z: i32) -> bool {
        !self.config.members && !self.is_free(x, z)
    }
    fn is_blocked(&self, at: Coord) -> bool {
        self.ground.collision.is_flagged(at.x, at.z, at.level, flag::WALK_BLOCKED)
    }

    /// Whether a loc that can be used covers a tile.
    fn has_loc(&self, at: Coord, gone_too: bool) -> bool {
        let zones = [-8, 0].into_iter().flat_map(|x| [-8, 0].map(|z| zone_index(at.x + x, at.z + z, at.level)));
        zones.flat_map(|zone| self.ground.all_locs_in(zone)).any(|id| {
            let loc = &self.ground.locs[id];
            let usable = |kind: i32| self.types.locs.at(kind).active;
            if gone_too {
                if !usable(loc.form.kind) && !usable(loc.base.kind) || !loc.is_active() && shape_layer(loc.form.shape) == Layer::Wall {
                    return false;
                }
            } else if !loc.is_active() || !usable(loc.form.kind) {
                return false;
            }
            let (width, length) = if loc.form.angle % 2 == 1 { (loc.length, loc.width) } else { (loc.width, loc.length) };
            (loc.at.x..loc.at.x + width).contains(&at.x) && (loc.at.z..loc.at.z + length).contains(&at.z)
        })
    }

    /// Some free tile between two distances from another.
    fn find_square(&self, from: Coord, near: i32, far: i32, vis: i32) -> Option<Coord> {
        let tiles = (from.x - far..=from.x + far).flat_map(|x| (from.z - far..=from.z + far).map(move |z| Coord { x, z, ..from }));
        let fits = |c: &Coord| {
            c.distance(from.x, from.z) >= near && !self.is_closed(c.x, c.z) && !self.is_blocked(*c) && (vis == 2 || self.sees(*c, from, vis == 0))
        };
        fastrand::choice(tiles.filter(fits).take(100).collect::<Vec<_>>())
    }

    pub(super) fn server_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        match op {
            COORDX => {
                let at = coord(s.int())?;
                s.push(at.x);
            }
            COORDY => {
                let at = coord(s.int())?;
                s.push(at.level);
            }
            COORDZ => {
                let at = coord(s.int())?;
                s.push(at.z);
            }
            DISTANCE => {
                let [a, b] = s.many();
                let (a, b) = (coord(a)?, coord(b)?);
                s.push(distance(a.x, a.z, b.x, b.z));
            }
            INZONE => {
                let [a, b, at] = s.many();
                let (a, b, at) = (coord(a)?, coord(b)?, coord(at)?);
                s.push_bool((a.x..=b.x).contains(&at.x) && (a.z..=b.z).contains(&at.z) && (a.level..=b.level).contains(&at.level));
            }
            LINEOFSIGHT | LINEOFWALK => {
                let [a, b] = s.many();
                let (a, b) = (coord(a)?, coord(b)?);
                s.push_bool(a.level == b.level && !self.is_closed(b.x, b.z) && self.sees(a, b, op == LINEOFWALK));
            }
            MAP_BLOCKED => {
                let at = coord(s.int())?;
                s.push_bool(self.is_closed(at.x, at.z) || self.is_blocked(at));
            }
            MAP_CLOCK => s.push(self.tick),
            MAP_FINDSQUARE => {
                let [from, near, far, vis] = s.many();
                if near < 0 || far < 0 {
                    return Err("An input number was negative.".into());
                }
                within(vis, 0, 2, "FindSquare")?;
                let found = self.find_square(coord(from)?, near, far, vis);
                s.push(found.map_or(from, Coord::pack));
            }
            MAP_INDOORS => {
                let at = coord(s.int())?;
                s.push_bool(self.ground.collision.is_flagged(at.x, at.z, at.level, flag::ROOF));
            }
            MAP_LIVE => s.push_bool(self.config.production),
            MAP_LOC | MAP_LOCADDUNSAFE => {
                let at = coord(s.int())?;
                s.push_bool(self.has_loc(at, op == MAP_LOCADDUNSAFE));
            }
            MAP_MEMBERS => s.push_bool(self.config.members),
            MAP_MULTIWAY => {
                let at = Coord::unpack(s.int());
                s.push_bool(self.ground.is_multiway(at));
            }
            MAP_PLAYERCOUNT => {
                let [a, b] = s.many();
                let (a, b) = (coord(a)?, coord(b)?);
                let inside = |c: Coord| c.level == a.level && (a.x..=b.x).contains(&c.x) && (a.z..=b.z).contains(&c.z);
                let count = self.everybody().into_iter().filter(|&p| self.players[p].is_valid() && inside(self.players[p].at)).count();
                s.push(count as i32);
            }
            MOVECOORD => {
                let [at, x, y, z] = s.many();
                let at = coord(at)?;
                s.push(pack(at.level + y, at.x + x, at.z + z));
            }
            PLAYERCOUNT => s.push(self.player_count() as i32),
            PROJANIM_MAP | PROJANIM_PL | PROJANIM_NPC => {
                let [from, to, spotanim, from_height, to_height, start, end, peak, arc] = s.many();
                let from = coord(from)?;
                check(&self.types.spotanims, spotanim, "Spotanim")?;
                let (x, z, target) = match op {
                    PROJANIM_MAP => {
                        let to = coord(to)?;
                        (to.x, to.z, 0)
                    }
                    PROJANIM_PL => {
                        let p = self.player_by_uid(to).ok_or_else(|| format!("attempted to use invalid player uid: {to}"))?;
                        let p = &self.players[p];
                        (p.at.x, p.at.z, -p.slot() - 1)
                    }
                    _ => {
                        let npc = self.npc_in(to & 0xffff).ok_or_else(|| format!("attempted to use invalid npc uid: {to}"))?;
                        let npc = &self.npcs[npc];
                        (npc.at.x, npc.at.z, npc.nid() + 1)
                    }
                };
                self.ground.shoot(from, x, z, Shot { target, spotanim, from_height, to_height, start, end, peak, arc });
            }
            SEQLENGTH => {
                let seq = s.int();
                s.push(valid(&self.types.seqs, seq, "Seq")?.duration);
            }
            SPOTANIM_MAP => {
                let [spotanim, at, height, delay] = s.many();
                let at = coord(at)?;
                check(&self.types.spotanims, spotanim, "Spotanim")?;
                self.ground.anim_map(at, spotanim, height, delay);
            }
            WORLD_DELAY => s.status = Status::WorldSuspended,
            MIDI_LENGTH => {
                let song = s.int();
                s.push(self.types.song(song).map_or(1, |m| (m / 600.0).ceil() as i32 + 1));
            }
            _ => return Err("is not implemented".into()),
        }
        Ok(())
    }
}
