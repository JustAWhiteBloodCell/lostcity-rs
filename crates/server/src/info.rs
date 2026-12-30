//! The two packets that tell a client who is around, where they go and what they look like.

use crate::{
    coord::{distance, fine, zone_index},
    npc::Npc,
    player::{Around, Player},
    socket::to_client as out,
    stats,
    walker::{PlayerId, Walker, npc_mask, player_mask as mask},
    world::World,
};
use lc_io::Writer;
use std::collections::HashMap;

/// How far players see, in tiles.
pub const VIEW: i32 = 15;
const MOST_PLAYERS: usize = 250;
const MOST_NPCS: usize = 255;
/// How often a crowded client tries to see further again, in ticks.
const RESIZE: i32 = 10;
/// How much a client can take in one packet.
const ROOM: usize = 4997;

const ADD_PLAYER: usize = 11 + 5 + 5 + 1 + 1;
const ADD_NPC: usize = 14 + 11 + 5 + 5 + 1;
const RUN: usize = 1 + 2 + 3 + 3 + 1;
const WALK: usize = 1 + 2 + 3 + 1;
const EXTEND: usize = 1 + 2;

#[derive(Default)]
struct Bits {
    data: Vec<u8>,
    used: usize,
}

impl Bits {
    fn put(&mut self, count: usize, value: i32) {
        for bit in (0..count).rev() {
            if self.used % 8 == 0 {
                self.data.push(0);
            }
            if value >> bit & 1 != 0 {
                *self.data.last_mut().unwrap_or(&mut 0) |= 0x80 >> (self.used % 8);
            }
            self.used += 1;
        }
    }
    fn fits(&self, bytes: usize, bits: usize, more: usize) -> bool {
        (self.used + bits).div_ceil(8) + bytes + more <= ROOM
    }
    fn steps(&mut self, w: &Walker, extend: bool) {
        self.put(1, 1);
        if w.run_dir != -1 {
            self.put(2, 2);
            self.put(3, w.walk_dir);
            self.put(3, w.run_dir);
        } else {
            self.put(2, 1);
            self.put(3, w.walk_dir);
        }
        self.put(1, extend as i32);
    }
    fn remove(&mut self) {
        self.put(1, 1);
        self.put(2, 3);
    }
    /// How somebody who is already known moves. Returns whether what else there is to say follows.
    fn known(&mut self, w: &Walker, bytes: usize, length: usize) -> bool {
        let moves = w.walk_dir != -1 || w.run_dir != -1;
        let bits = if w.run_dir != -1 { RUN } else if moves { WALK } else { EXTEND };
        let extend = length > 0 && self.fits(bytes, bits, length);
        if moves {
            self.steps(w, extend);
        } else if extend {
            self.put(1, 1);
            self.put(2, 0);
        } else {
            self.put(1, 0);
        }
        extend
    }
    /// Puts the blocks after the bits.
    fn finish(mut self, count: usize, blocks: Writer) -> Vec<u8> {
        if !blocks.data.is_empty() {
            self.put(count, -1);
        }
        self.data.extend(blocks.data);
        self.data
    }
}

/// Who stands on each tile, for clients that see too many to look at whole zones.
pub struct Crowd(HashMap<i32, Vec<i32>>);

impl Crowd {
    pub(crate) fn new(world: &World) -> Self {
        let mut tiles: HashMap<i32, Vec<i32>> = HashMap::new();
        for id in world.everybody() {
            let p = &world.players[id];
            tiles.entry(p.at.pack()).or_default().push(p.slot());
        }
        Crowd(tiles)
    }
}

fn text_size(say: &Option<String>) -> usize {
    say.as_ref().map_or(0, |s| s.chars().count() + 1)
}

fn put_anim(w: &mut Writer, it: &Walker) {
    w.p2(it.anim);
    w.p1(it.anim_delay);
}
fn put_facing(w: &mut Writer, it: &Walker) {
    let (x, z) = it.face_square.or(it.facing).unwrap_or((fine(it.at.x, 1), fine(it.at.z, 1)));
    w.p2(x);
    w.p2(z);
}
fn put_hit(w: &mut Writer, (damage, kind): (i32, i32), level: i32, base: i32) {
    [damage, kind, level, base].into_iter().for_each(|v| w.p1(v));
}
fn put_spotanim(w: &mut Writer, it: &Walker) {
    let (id, height, delay) = it.spotanim;
    w.p2(id);
    w.p4(height << 16 | delay);
}

impl Player {
    /// How much there is to say about this player in this tick.
    fn news_size(&self) -> usize {
        let m = self.masks;
        if m == 0 {
            return 0;
        }
        let is = |bit: u32, size: usize| if m & bit != 0 { size } else { 0 };
        1 + (m > 0xff) as usize
            + is(mask::APPEARANCE, self.appearance.len() + 1)
            + is(mask::ANIM, 3)
            + is(mask::FACE_ENTITY, 2)
            + is(mask::SAY, text_size(&self.say))
            + is(mask::DAMAGE, 4)
            + is(mask::DAMAGE2, 4)
            + is(mask::FACE_COORD, 4)
            + is(mask::CHAT, self.chat.as_ref().map_or(0, |c| c.3.len() + 4))
            + is(mask::SPOT_ANIM, 6)
            + is(mask::EXACT_MOVE, 9)
    }
    fn intro_size(&self) -> usize {
        1 + self.appearance.len() + 1 + 2 + 4
    }

    fn put_news(&self, w: &mut Writer, masks: u32, origin: (i32, i32)) {
        if masks > 0xff {
            let masks = masks | mask::BIG;
            w.p1(masks as i32);
            w.p1((masks >> 8) as i32);
        } else {
            w.p1(masks as i32);
        }
        let is = |bit: u32| masks & bit != 0;
        let (level, base) = (self.data.levels[stats::HITPOINTS] as i32, self.data.base[stats::HITPOINTS] as i32);
        if is(mask::APPEARANCE) {
            w.p1(self.appearance.len() as i32);
            w.data.extend(&self.appearance);
        }
        if is(mask::ANIM) {
            put_anim(w, self);
        }
        if is(mask::FACE_ENTITY) {
            w.p2(self.face_entity);
        }
        if is(mask::SAY) {
            w.pstr(self.say.as_deref().unwrap_or(""));
        }
        if is(mask::DAMAGE) {
            put_hit(w, self.hits[0], level, base);
        }
        if is(mask::FACE_COORD) {
            put_facing(w, self);
        }
        if is(mask::CHAT)
            && let Some((colour, effect, rights, text)) = &self.chat
        {
            [*colour, *effect, *rights, text.len() as i32].into_iter().for_each(|v| w.p1(v));
            w.data.extend(text);
        }
        if is(mask::SPOT_ANIM) {
            put_spotanim(w, self);
        }
        if is(mask::EXACT_MOVE)
            && let Some(m) = self.exact_move
        {
            [m.from.0 - origin.0, m.from.1 - origin.1, m.to.0 - origin.0, m.to.1 - origin.1].into_iter().for_each(|v| w.p1(v));
            w.p2(m.start);
            w.p2(m.end);
            w.p1(m.facing);
        }
        if is(mask::DAMAGE2) {
            put_hit(w, self.hits[1], level, base);
        }
    }
}

impl Npc {
    fn news_size(&self) -> usize {
        let m = self.masks;
        if m == 0 {
            return 0;
        }
        let is = |bit: u32, size: usize| if m & bit != 0 { size } else { 0 };
        1 + is(npc_mask::DAMAGE2, 4)
            + is(npc_mask::ANIM, 3)
            + is(npc_mask::FACE_ENTITY, 2)
            + is(npc_mask::SAY, text_size(&self.say))
            + is(npc_mask::DAMAGE, 4)
            + is(npc_mask::CHANGE_TYPE, 2)
            + is(npc_mask::SPOT_ANIM, 6)
            + is(npc_mask::FACE_COORD, 4)
    }

    fn put_news(&self, w: &mut Writer, masks: u32) {
        w.p1(masks as i32);
        let is = |bit: u32| masks & bit != 0;
        let (level, base) = (self.levels[stats::HITPOINTS], self.base[stats::HITPOINTS]);
        if is(npc_mask::DAMAGE2) {
            put_hit(w, self.hits[1], level, base);
        }
        if is(npc_mask::ANIM) {
            put_anim(w, self);
        }
        if is(npc_mask::FACE_ENTITY) {
            w.p2(self.face_entity);
        }
        if is(npc_mask::SAY) {
            w.pstr(self.say.as_deref().unwrap_or(""));
        }
        if is(npc_mask::DAMAGE) {
            put_hit(w, self.hits[0], level, base);
        }
        if is(npc_mask::CHANGE_TYPE) {
            w.p2(self.kind);
        }
        if is(npc_mask::SPOT_ANIM) {
            put_spotanim(w, self);
        }
        if is(npc_mask::FACE_COORD) {
            put_facing(w, self);
        }
    }
}

/// The corner of the map that a client has loaded.
pub fn map_corner(origin: (i32, i32)) -> (i32, i32) {
    (((origin.0 >> 3) - 6) << 3, ((origin.1 >> 3) - 6) << 3)
}

/// The zones that can be seen from somewhere.
fn zones_near(at: crate::coord::Coord, view: i32) -> impl Iterator<Item = u32> {
    let range = move |v: i32| (v - view).max(0) >> 3..=(v + view) >> 3;
    range(at.x).flat_map(move |x| range(at.z).map(move |z| zone_index(x << 3, z << 3, at.level)))
}

impl World {
    pub(crate) fn update_info(&mut self, id: PlayerId, crowd: &Crowd) {
        let mut around = std::mem::take(&mut self.players[id].around);
        let p = &self.players[id];
        let moved = p.last_at.filter(|l| l.level == p.at.level).map_or(i32::MAX, |l| (l.x - p.at.x).abs().max((l.z - p.at.z).abs()));
        if moved > around.view {
            around.players.clear();
            around.since_resize = 0;
            around.view = VIEW;
            if self.nearest(id, &around, crowd).len() >= MOST_PLAYERS {
                around.view -= 1;
            }
        } else {
            around.resize();
        }
        let players = self.player_info(id, &mut around, crowd);
        if moved > VIEW {
            for nid in std::mem::take(&mut around.npcs) {
                self.observe(nid, -1);
            }
        }
        let npcs = self.npc_info(id, &mut around);
        let p = &mut self.players[id];
        p.around = around;
        p.send(out::PLAYER_INFO, |w| w.data = players);
        p.send(out::NPC_INFO, |w| w.data = npcs);
    }

    fn observe(&mut self, nid: i32, by: i32) {
        if let Some(npc) = self.npc_in(nid) {
            self.npcs[npc].observers += by;
        }
    }

    fn player_info(&self, id: PlayerId, around: &mut Around, crowd: &Crowd) -> Vec<u8> {
        let me = &self.players[id];
        let corner = map_corner(me.origin);
        let (mut bits, mut blocks) = (Bits::default(), Writer::default());

        let own = me.news_size();
        if me.tele {
            bits.put(1, 1);
            bits.put(2, 3);
            bits.put(2, me.at.level);
            bits.put(7, me.at.x - corner.0);
            bits.put(7, me.at.z - corner.1);
            bits.put(1, me.jump as i32);
            bits.put(1, (own > 0) as i32);
        } else {
            bits.known(me, 0, own);
        }
        if own > 0 {
            me.put_news(&mut blocks, me.masks & !mask::CHAT, corner);
        }

        let mut bytes = own;
        bits.put(8, around.players.len() as i32);
        let view = around.view;
        around.players.retain(|&slot| {
            let other = self.player_in(slot).map(|p| &self.players[p]);
            let seen = |o: &&Player| !o.tele && o.at.level == me.at.level && me.at.distance(o.at.x, o.at.z) <= view && o.active && o.visibility != 2;
            let Some(other) = other.filter(seen) else {
                bits.remove();
                return false;
            };
            let length = other.news_size();
            if bits.known(other, bytes + 2, length) {
                other.put_news(&mut blocks, other.masks, corner);
            }
            bytes += length + 2;
            true
        });

        let near = if view < VIEW { self.nearest(id, around, crowd) } else { self.in_view(id, around) };
        for slot in near {
            let Some(other) = self.player_in(slot).map(|p| &self.players[p]).filter(|o| o.visibility != 2) else { continue };
            let length = other.intro_size() + other.news_size();
            if around.players.len() >= MOST_PLAYERS || !bits.fits(bytes + 2, ADD_PLAYER, length) {
                break;
            }
            bits.put(11, slot);
            bits.put(5, other.at.x - me.at.x);
            bits.put(5, other.at.z - me.at.z);
            bits.put(1, other.jump as i32);
            bits.put(1, 1);
            let mut masks = other.masks & !mask::APPEARANCE | mask::FACE_COORD;
            if around.looks.insert(slot, other.last_appearance) != Some(other.last_appearance) {
                masks |= mask::APPEARANCE;
            }
            if other.face_entity != -1 {
                masks |= mask::FACE_ENTITY;
            }
            other.put_news(&mut blocks, masks, corner);
            around.players.push(slot);
            bytes += length + 2;
        }
        bits.finish(11, blocks)
    }

    fn is_new(&self, id: PlayerId, around: &Around, slot: i32) -> bool {
        let me = &self.players[id];
        slot != me.slot() && !around.players.contains(&slot) && self.player_in(slot).is_some_and(|p| {
            let at = self.players[p].at;
            at.level == me.at.level && distance(at.x, at.z, me.at.x, me.at.z) <= around.view
        })
    }

    /// Players that a client does not know yet, zone by zone.
    fn in_view(&self, id: PlayerId, around: &Around) -> Vec<i32> {
        let zones = zones_near(self.players[id].at, around.view).filter_map(|z| self.ground.zone(z));
        let new = zones.flat_map(|z| &z.players).copied().filter(|&slot| self.is_new(id, around, slot));
        new.take(MOST_PLAYERS - around.players.len()).collect()
    }

    /// The same, but the nearest first, going around in a spiral.
    fn nearest(&self, id: PlayerId, around: &Around, crowd: &Crowd) -> Vec<i32> {
        let at = self.players[id].at;
        let (view, most) = (around.view, MOST_PLAYERS - around.players.len());
        let (mut dx, mut dz, mut step) = (0, 0, (0, -1));
        let mut found = Vec::new();
        for _ in 0..4 * view * view {
            if -view < dx && dx <= view && -view < dz && dz <= view {
                let here = crowd.0.get(&crate::coord::pack(at.level, at.x + dx, at.z + dz));
                found.extend(here.into_iter().flatten().copied().filter(|&slot| self.is_new(id, around, slot)));
                if found.len() >= most {
                    found.truncate(most);
                    break;
                }
            }
            if dx == dz || dx < 0 && dx == -dz || dx > 0 && dx == 1 - dz {
                step = (-step.1, step.0);
            }
            dx += step.0;
            dz += step.1;
        }
        found
    }

    fn npc_info(&mut self, id: PlayerId, around: &mut Around) -> Vec<u8> {
        let at = self.players[id].at;
        let (mut bits, mut blocks) = (Bits::default(), Writer::default());
        let mut bytes = 0;
        bits.put(8, around.npcs.len() as i32);
        let seen = |o: &Npc| o.at.level == at.level && at.distance(o.at.x, o.at.z) <= VIEW && o.active;
        let mut lost = Vec::new();
        around.npcs.retain(|&nid| {
            let Some(other) = self.npc_in(nid).map(|n| &self.npcs[n]).filter(|o| !o.tele && seen(o)) else {
                bits.remove();
                lost.push(nid);
                return false;
            };
            let length = other.news_size();
            if bits.known(other, bytes + 1, length) {
                other.put_news(&mut blocks, other.masks);
            }
            bytes += length + 1;
            true
        });
        lost.into_iter().for_each(|nid| self.observe(nid, -1));

        let zones = zones_near(at, VIEW).filter_map(|z| self.ground.zone(z));
        let known = &around.npcs;
        let new = zones.flat_map(|z| &z.npcs).copied().filter(|nid| !known.contains(nid));
        let new: Vec<i32> = new.filter(|&nid| self.npc_in(nid).is_some_and(|n| seen(&self.npcs[n]))).take(MOST_NPCS - known.len()).collect();
        for nid in new {
            let Some(other) = self.npc_in(nid).map(|n| &mut self.npcs[n]) else { continue };
            let length = 1 + 2 + 4 + other.news_size();
            if !bits.fits(bytes + 1, ADD_NPC, length) {
                break;
            }
            bits.put(14, nid);
            bits.put(11, other.kind);
            bits.put(5, other.at.x - at.x);
            bits.put(5, other.at.z - at.z);
            bits.put(1, other.jump as i32);
            bits.put(1, 1);
            let entity = if other.face_entity != -1 { npc_mask::FACE_ENTITY } else { 0 };
            other.put_news(&mut blocks, other.masks | npc_mask::FACE_COORD | entity);
            other.observers += 1;
            around.npcs.push(nid);
            bytes += length + 1;
        }
        bits.finish(14, blocks)
    }
}

impl Around {
    /// Sees less far in a crowd, and further again once that is over.
    fn resize(&mut self) {
        if self.players.len() >= MOST_PLAYERS {
            self.view = (self.view - 1).max(1);
            self.since_resize = 0;
            return;
        }
        self.since_resize += 1;
        if self.since_resize >= RESIZE {
            if self.view < VIEW {
                self.view += 1;
            } else {
                self.since_resize = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits() {
        let mut b = Bits::default();
        b.put(1, 1);
        b.put(2, 3);
        b.put(7, 5);
        assert_eq!(b.data, [0b1110_0001, 0b0100_0000]);
        let mut w = Writer::default();
        w.p1(9);
        assert_eq!(b.finish(11, w), [0b1110_0001, 0b0111_1111, 0b1111_1000, 9]);
    }
}
