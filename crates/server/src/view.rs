//! What a client is told about the map, the things on it and inventories.

use crate::{
    coord::{Coord, zone_corner, zone_index},
    info::map_corner,
    socket::{Packet, Size, to_client as out},
    walker::PlayerId,
    world::World,
};
use lc_io::Writer;

impl World {
    /// Lets a client load another part of the map once the player gets near the edge.
    pub(crate) fn rebuild_normal(&mut self, id: PlayerId, again: bool) {
        let p = &mut self.players[id];
        let (x, z) = (p.at.x, p.at.z);
        let inside = |v: i32, origin: i32| (((origin >> 3) - 4) << 3..((origin >> 3) + 5) << 3).contains(&v);
        if inside(x, p.origin.0) && inside(z, p.origin.1) && !again {
            return;
        }
        p.send_shorts(out::REBUILD_NORMAL, &[x >> 3, z >> 3]);
        p.origin = (x, z);
        p.loaded_zones.clear();
    }

    fn zone_script(&mut self, id: PlayerId, name: String) {
        if let Some(script) = self.scripts.by_name(&name).cloned() {
            self.enqueue_engine(id, script);
        }
    }

    pub(crate) fn update_map(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        let corner = map_corner(p.origin);
        for c in std::mem::take(&mut p.cameras) {
            p.send(if c.moves { out::CAM_MOVETO } else { out::CAM_LOOKAT }, |w| {
                w.p1(c.at.x - corner.0);
                w.p1(c.at.z - corner.1);
                w.p2(c.height);
                w.p1(c.speed);
                w.p1(c.multiplier);
            });
        }
        let at = p.at;
        let square = Coord { level: 0, x: at.x >> 6 << 6, z: at.z >> 6 << 6 }.pack();
        let last = std::mem::replace(&mut p.last_map_zone, square);
        if last != square {
            if last != -1 {
                let c = Coord::unpack(last);
                self.zone_script(id, format!("[mapzoneexit,0_{}_{}]", c.x >> 6, c.z >> 6));
            }
            self.zone_script(id, format!("[mapzone,0_{}_{}]", at.x >> 6, at.z >> 6));
        }
        let zone = Coord { x: at.x >> 3 << 3, z: at.z >> 3 << 3, ..at };
        let p = &mut self.players[id];
        let last = std::mem::replace(&mut p.last_zone, zone.pack());
        if last != zone.pack() {
            let (ox, oz) = (p.origin.0 >> 3, p.origin.1 >> 3);
            let near = (at.x >> 3) - 3..=(at.x >> 3) + 3;
            let near = near.flat_map(|x| ((at.z >> 3) - 3..=(at.z >> 3) + 3).map(move |z| (x, z)));
            p.active_zones = near.filter(|(x, z)| (x - ox).abs() <= 6 && (z - oz).abs() <= 6).map(|(x, z)| zone_index(x << 3, z << 3, at.level)).collect();
            let was = Coord::unpack(last);
            let multi = self.ground.is_multiway(zone);
            if (last != -1 && self.ground.is_multiway(was)) != multi {
                self.players[id].send(out::SET_MULTIWAY, |w| w.p1(multi as i32));
            }
            let name = |kind: &str, c: Coord| format!("[{kind},{}_{}_{}_{}_{}]", c.level, c.x >> 6, c.z >> 6, c.x & 0x38, c.z & 0x38);
            if last != -1 {
                self.zone_script(id, name("zoneexit", was));
            }
            self.zone_script(id, name("zone", zone));
        }
    }

    pub(crate) fn update_zones(&mut self, id: PlayerId) {
        let World { players, ground, .. } = self;
        let p = &mut players[id];
        let corner = map_corner(p.origin);
        let hash = p.hash;
        for zone in p.active_zones.clone() {
            let c = zone_corner(zone);
            let (x, z) = (c.x - corner.0, c.z - corner.1);
            let place = |w: &mut Writer| {
                w.p1(x);
                w.p1(z);
            };
            let mut messages = Vec::new();
            if !p.loaded_zones.contains(&zone) {
                p.send(out::ZONE_FULL_FOLLOWS, place);
                messages = ground.whole_zone(zone, hash);
                if !messages.is_empty() {
                    p.send(out::ZONE_PARTIAL_FOLLOWS, place);
                }
            }
            let send = |p: &mut crate::player::Player, message: &crate::ground::Message| {
                let mut w = Writer::default();
                message.write(&mut w);
                p.send(Packet(message.opcode(), Size::Fixed(w.data.len())), |out| out.data = w.data);
            };
            messages.iter().for_each(|m| send(p, m));
            if let Some(shared) = ground.zone(zone).map(|z| &z.shared).filter(|s| !s.is_empty()) {
                p.send(out::ZONE_PARTIAL_ENCLOSED, |w| {
                    place(w);
                    w.data.extend(shared);
                });
            }
            if let Some(own) = ground.own_events(zone, hash) {
                p.send(out::ZONE_PARTIAL_FOLLOWS, place);
                own.into_iter().for_each(|m| send(p, m));
            }
        }
        p.loaded_zones = p.active_zones.clone();
    }

    pub(crate) fn update_invs(&mut self, id: PlayerId) {
        let types = self.types.clone();
        let (mut weigh, mut first) = (false, false);
        for at in 0..self.players[id].shown.len() {
            let Some(shown) = self.players[id].shown.get(at).copied() else { continue };
            let owner = if shown.owner == -1 { None } else { Some(self.player_by_uid(shown.owner)) };
            // Changes stay marked until the tick is over, for whoever else looks.
            let inv = match owner {
                None => Some(self.shared_inv(shown.inv)),
                Some(owner) => owner.and_then(|owner| self.inv(owner, shown.inv)),
            };
            let Some(inv) = inv.filter(|i| shown.fresh || !i.changed.is_empty()).cloned() else { continue };
            let p = &mut self.players[id];
            if shown.fresh {
                p.send_inv(&types, shown.com, &inv);
                p.shown[at].fresh = false;
                first |= owner.is_some();
            } else {
                p.send_slots(shown.com, &inv, inv.changed.iter().copied());
            }
            weigh |= owner.is_some() && types.invs.at(shown.inv).runweight;
        }
        let p = &mut self.players[id];
        let before = p.weight;
        if weigh {
            p.weigh(&types);
        }
        if first || p.weight != before {
            let kg = p.weight / 1000;
            p.send_shorts(out::UPDATE_RUNWEIGHT, &[kg]);
        }
    }
}
