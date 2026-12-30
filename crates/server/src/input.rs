//! What clients send, and what that does.

use crate::{
    inventory::Inventory,
    orders::{self, Order},
    socket::{Size, to_client as out},
    trigger::*,
    types::ObjType,
    vm::Status,
    walker::{PlayerId, Target, player_mask},
    world::World,
};
use lc_cache::interface::{Button, Component, Kind};
use lc_io::{Reader, text};

/// How many packets of each kind are handled in a tick: those of the player, and those that the client sends by itself.
const OWN: i32 = 5;
const CLIENT: i32 = 20;
/// How long automatic bans and mutes last, in milliseconds.
const TWO_DAYS: i64 = 172_800_000;
/// How much of what is watched is kept at most before it is sent on.
const TRACKED: usize = 5000;
const MEMBERS_ONLY: &str = "To use this item please login to a members' server.";

/// Whom a spell can be cast on, in the mask of its component.
const ON_OBJ: u16 = 1;
const ON_NPC: u16 = 2;
const ON_LOC: u16 = 4;
const ON_PLAYER: u16 = 8;
const ON_HELD: u16 = 16;

/// What the player does with something out there.
enum How {
    Option(usize),
    Item,
    Spell,
}

fn size_of(opcode: u8) -> Option<Size> {
    use Size::*;
    Some(match opcode {
        181 | 145 | 85 | 232 | 93 | 214 => Fixed(0),
        149 | 49 | 46 | 168 | 125 | 137 | 255 | 146 => Fixed(1),
        81 | 73 | 252 | 21 | 178 | 30 | 247 | 220 | 51 | 13 | 189 | 69 | 86 | 166 => Fixed(2),
        88 | 161 => Fixed(3),
        224 | 193 | 195 | 122 | 133 | 108 | 138 | 180 => Fixed(4),
        97 | 4 | 110 | 147 | 22 | 10 | 45 | 196 | 53 | 126 | 76 | 177 | 40 | 191 | 79 | 44 | 111 | 124 | 248 | 227 => Fixed(6),
        253 => Fixed(7),
        241 | 160 | 218 | 16 | 112 | 251 | 192 | 203 | 235 => Fixed(8),
        94 => Fixed(10),
        55 | 184 | 200 => Fixed(12),
        27 => Fixed(13),
        229 | 130 | 154 | 67 | 236 | 234 | 107 | 156 | 34 => Byte,
        _ => return None,
    })
}

/// An option as the types write it. Options called "hidden" are only there for scripts.
fn shown(option: &Option<String>) -> bool {
    option.as_deref().is_some_and(|o| o != "hidden")
}

fn usable(c: &Component) -> bool {
    matches!(c.kind, Kind::Inv { usable: true, .. })
}

impl World {
    /// Handles what a client sent since the last tick. False if nobody is connected.
    pub(crate) fn read_client(&mut self, id: PlayerId) -> bool {
        let tick = self.tick;
        let p = &mut self.players[id];
        p.user_path = false;
        p.op_called = false;
        if p.socket.as_ref().is_some_and(|s| s.line.is_closed()) {
            p.socket = None;
            self.log(id, orders::ENGINE, "Connection closed".into());
            return false;
        }
        let Some(socket) = &p.socket else { return false };
        let before = socket.bytes_in;
        p.last_connected = tick;
        let (mut own, mut client) = (0, 0);
        while own < OWN && client < CLIENT {
            let Some((opcode, data)) = self.players[id].socket.as_mut().and_then(|s| s.read(size_of)) else { break };
            match opcode {
                181 | 214 | 195 | 81 | 122 | 49 | 46 | 73 | 133 | 168 | 88 | 130 | 154 | 125 | 137 | 85 | 255 | 232 => {}
                145 | 193 | 149 | 224 | 229 => {
                    self.watch(id, opcode, &data);
                    client += 1;
                }
                _ if self.handle(id, opcode, &mut Reader::new(&data)).is_some() => own += 1,
                _ => client += 1,
            }
        }
        let p = &mut self.players[id];
        if p.socket.as_ref().is_some_and(|s| s.bytes_in > before) {
            p.last_response = tick;
        }
        true
    }

    /// Keeps how somebody moves the mouse and so on, if staff wants to see it.
    fn watch(&mut self, id: PlayerId, opcode: u8, data: &[u8]) {
        let kind = match opcode {
            193 => 1,
            149 => 2,
            224 => 3,
            229 => 4,
            _ => {
                if !self.config.debug {
                    self.players[id].request_idle_logout = true;
                }
                return;
            }
        };
        let tracking = &self.players[id].tracking;
        if !tracking.active || kind == 4 && !(1..=160).contains(&data.len()) {
            return;
        }
        if tracking.data.data.len() + data.len() + 2 > TRACKED {
            self.flush_tracking(id);
        }
        let w = &mut self.players[id].tracking.data;
        w.p1(kind);
        if kind == 4 {
            w.p1(data.len() as i32);
        }
        w.data.extend(data);
    }
    pub(crate) fn flush_tracking(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        if p.tracking.active && !p.tracking.data.data.is_empty() {
            let data = std::mem::take(&mut p.tracking.data.data);
            self.orders.push(Order::InputTrack { session: p.session.clone(), data });
        }
    }

    /// Does what a packet asks for. `None` if that made no sense.
    fn handle(&mut self, id: PlayerId, opcode: u8, r: &mut Reader) -> Option<()> {
        let which = |of: [u8; 5]| of.iter().position(|&o| o == opcode);
        if let Some(op) = which([97, 4, 110, 147, 22]) {
            return self.act_on_obj(id, How::Option(op), r);
        } else if let Some(op) = which([252, 21, 178, 30, 247]) {
            return self.act_on_npc(id, How::Option(op), r);
        } else if let Some(op) = which([10, 45, 196, 53, 126]) {
            return self.act_on_loc(id, How::Option(op), r);
        } else if let Some(op) = which([220, 51, 13, 189, 69]) {
            return self.act_on_player(id, How::Option(op), r);
        } else if let Some(op) = which([76, 177, 40, 191, 79]) {
            return self.held_option(id, op, r);
        } else if let Some(op) = which([44, 111, 124, 248, 227]) {
            return self.inv_button(id, op, r);
        }
        match opcode {
            241 => self.act_on_obj(id, How::Spell, r),
            55 => self.act_on_obj(id, How::Item, r),
            108 => self.act_on_npc(id, How::Spell, r),
            160 => self.act_on_npc(id, How::Item, r),
            218 => self.act_on_loc(id, How::Spell, r),
            184 => self.act_on_loc(id, How::Item, r),
            138 => self.act_on_player(id, How::Spell, r),
            16 => self.act_on_player(id, How::Item, r),
            112 => self.cast_on_held(id, r),
            200 => self.use_on_held(id, r),
            253 => self.drag(id, r),
            86 => self.button(id, r.g2()),
            93 => {
                self.players[id].close_requested = true;
                Some(())
            }
            166 => self.go_on(id, Status::PauseButton, None),
            180 => self.go_on(id, Status::CountDialog, Some(r.g4().max(0))),
            146 => {
                let tab = r.g1();
                if tab > 13 {
                    return None;
                }
                if let Some(script) = self.scripts.find_exact(TUTORIAL, -1, -1).cloned() {
                    self.play_new(id, &script, None, &[], true);
                }
                Some(())
            }
            67 | 234 | 236 => self.walk(id, opcode, r),
            94 => self.report(id, r),
            235 | 203 | 192 | 251 => {
                let other = r.g8();
                let p = &mut self.players[id];
                if p.social_protect || text::from_userhash(other) == "invalid_name" {
                    return None;
                }
                p.social_protect = true;
                let name = p.name.clone();
                self.orders.push(match opcode {
                    235 => Order::FriendAdd { name, other },
                    203 => Order::FriendRemove { name, other },
                    192 => Order::IgnoreAdd { name, other },
                    _ => Order::IgnoreRemove { name, other },
                });
                Some(())
            }
            161 => {
                let p = &mut self.players[id];
                let private = {
                    let chat = &mut p.data.chat;
                    (chat.public, chat.private, chat.trade) = (r.g1(), r.g1(), r.g1());
                    chat.private
                };
                self.orders.push(Order::ChatMode { name: p.name.clone(), private });
                Some(())
            }
            107 => self.whisper(id, r),
            156 => self.talk(id, r),
            27 => self.design(id, r),
            34 => {
                let input = r.gstr();
                self.cheat(id, &input)
            }
            _ => None,
        }
    }

    // Things out there

    /// What the player uses on something: which item and slot, as long as they really have it there.
    fn used_item(&mut self, id: PlayerId, r: &mut Reader) -> Option<(i32, i32)> {
        let (obj, slot, com) = (r.g2(), r.g2(), r.g2());
        let types = self.types.clone();
        types.interfaces.get(com as usize).filter(|c| usable(c))?;
        (self.players[id].is_visible(&types, com) && self.shown_inv(id, com)?.has_at(slot, obj)).then_some((obj, slot))
    }
    fn spell(&self, id: PlayerId, com: i32, on: u16) -> Option<i32> {
        let c = self.types.interfaces.get(com as usize)?;
        (c.target_mask & on != 0 && self.players[id].is_visible(&self.types, com)).then_some(com)
    }

    /// Sends the player after something, or tells the client that they are not going there.
    fn act(&mut self, id: PlayerId, how: How, first: i32, cast: u16, r: &mut Reader, find: impl FnOnce(&Self) -> Option<Target>) -> Option<()> {
        let done = self.try_act(id, how, first, cast, r, find);
        if done.is_none() {
            self.players[id].send(out::UNSET_MAP_FLAG, |_| {});
        }
        done
    }
    fn try_act(&mut self, id: PlayerId, how: How, first: i32, cast: u16, r: &mut Reader, find: impl FnOnce(&Self) -> Option<Target>) -> Option<()> {
        if self.players[id].delayed {
            return None;
        }
        let target = find(self)?;
        let (trigger, com) = match how {
            How::Option(op) => {
                self.clear_action(id);
                (first + op as i32, -1)
            }
            How::Item => {
                let (obj, slot) = self.used_item(id, r)?;
                self.clear_action(id);
                let members = self.types.objs.at(obj).members && !self.config.members;
                let p = &mut self.players[id];
                if members {
                    p.message(MEMBERS_ONLY);
                    return None;
                }
                (p.last_use_item, p.last_use_slot) = (obj, slot);
                // Scripts for items used on players are found by the item.
                (first + APNPCU - APNPC1, if first == APPLAYER1 { obj } else { -1 })
            }
            How::Spell => {
                let com = self.spell(id, r.g2(), cast)?;
                self.clear_action(id);
                (first + APNPCT - APNPC1, com)
            }
        };
        self.send_player(id, target, trigger, com);
        self.players[id].op_called = true;
        Some(())
    }

    fn act_on_npc(&mut self, id: PlayerId, how: How, r: &mut Reader) -> Option<()> {
        let nid = r.g2();
        let op = if let How::Option(op) = how { Some(op) } else { None };
        self.act(id, how, APNPC1, ON_NPC, r, |w| {
            let npc = w.npc_in(nid).filter(|&n| !w.npcs[n].delayed && w.players[id].around.npcs.contains(&nid))?;
            op.is_none_or(|op| shown(&w.npcs[npc].config(&w.types).ops[op])).then_some(Target::Npc(npc))
        })
    }
    fn act_on_player(&mut self, id: PlayerId, how: How, r: &mut Reader) -> Option<()> {
        let slot = r.g2();
        self.act(id, how, APPLAYER1, ON_PLAYER, r, |w| w.player_in(slot).filter(|_| w.players[id].around.players.contains(&slot)).map(Target::Player))
    }
    /// A tile on the map that the client has.
    fn tile(&self, id: PlayerId, x: i32, z: i32) -> Option<crate::coord::Coord> {
        let p = &self.players[id];
        ((x - p.origin.0).abs() <= 52 && (z - p.origin.1).abs() <= 52).then_some(crate::coord::Coord { x, z, level: p.at.level })
    }
    fn act_on_loc(&mut self, id: PlayerId, how: How, r: &mut Reader) -> Option<()> {
        let (x, z, kind) = (r.g2(), r.g2(), r.g2());
        let op = if let How::Option(op) = how { Some(op) } else { None };
        self.act(id, how, APLOC1, ON_LOC, r, |w| {
            let loc = w.ground.find_loc(w.tile(id, x, z)?, kind)?;
            let mut t = w.types.locs.get(kind)?;
            if t.multivarbit != -1 {
                let state = w.players[id].varbit(&w.types, t.multivarbit);
                let now = usize::try_from(state).ok().and_then(|s| t.multiloc.get(s));
                t = now.and_then(|&now| w.types.locs.get(now)).unwrap_or(t);
            }
            op.is_none_or(|op| shown(&t.ops[op])).then_some(Target::Loc(loc))
        })
    }
    fn act_on_obj(&mut self, id: PlayerId, how: How, r: &mut Reader) -> Option<()> {
        let (x, z, kind) = (r.g2(), r.g2(), r.g2());
        let op = if let How::Option(op) = how { Some(op) } else { None };
        self.act(id, how, APOBJ1, ON_OBJ, r, |w| {
            let obj = w.ground.find_obj(w.tile(id, x, z)?, kind, w.players[id].hash)?;
            op.is_none_or(|op| shown(&w.types.objs.at(kind).ops[op])).then_some(Target::Obj(obj))
        })
    }

    fn walk(&mut self, id: PlayerId, opcode: u8, r: &mut Reader) -> Option<()> {
        // The client says more about clicks on the minimap.
        let left = r.remaining().saturating_sub(5 + if opcode == 236 { 14 } else { 0 });
        let running = r.g1();
        let (x, z) = (r.g2(), r.g2());
        let mut path = vec![(x, z)];
        path.extend((0..(left / 2).min(24)).map(|_| (x + r.g1b(), z + r.g1b())));
        let p = &mut self.players[id];
        if p.delayed {
            p.send(out::UNSET_MAP_FLAG, |_| {});
            return None;
        }
        if running > 1 || p.at.distance(x, z) > 104 {
            p.unset_map_flag();
            return None;
        }
        if opcode != 67 {
            self.clear_action(id);
        }
        let p = &mut self.players[id];
        p.temp_run = running == 1 && p.data.energy >= 100;
        if self.config.client_routes {
            p.user_path = true;
            p.follow_path(path);
            self.walktrigger(id);
        } else if let Some(&(x, z)) = path.last() {
            self.find_way_to(id, x, z);
        }
        Some(())
    }

    // Items and buttons

    /// The inventory that a component shows, if the client can see it.
    fn seen_inv(&mut self, id: PlayerId, com: i32) -> Option<&mut Inventory> {
        if !self.players[id].is_visible(&self.types, com) {
            return None;
        }
        self.shown_inv(id, com)
    }
    fn no_trigger(&mut self, id: PlayerId, trigger: &str, subject: &str) {
        if self.config.debug {
            self.players[id].message(&format!("No trigger for [{trigger},{subject}]"));
        }
    }

    fn held_option(&mut self, id: PlayerId, op: usize, r: &mut Reader) -> Option<()> {
        let (obj, slot, com) = (r.g2(), r.g2(), r.g2());
        let types = self.types.clone();
        let c = types.interfaces.get(com as usize)?;
        if self.players[id].delayed || !matches!(c.kind, Kind::Inv { ops: true, .. } | Kind::InvText { ops: true, .. }) || !self.seen_inv(id, com)?.has_at(slot, obj) {
            return None;
        }
        let t = types.objs.at(obj);
        let option = t.iops[op].as_deref()?;
        let p = &mut self.players[id];
        (p.last_item, p.last_slot) = (obj, slot);
        if i32::from(c.layer) != p.main {
            self.clear_action(id);
        }
        self.players[id].move_click = false;
        if op != 4 {
            self.log(id, orders::MODERATOR, format!("{option} {}", types.objs.name(obj)));
        }
        match self.scripts.find(OPHELD1 + op as i32, obj, t.category).cloned() {
            Some(script) => self.play_new(id, &script, None, &[], true),
            None => self.no_trigger(id, &format!("opheld{}", op + 1), types.objs.name(obj)),
        }
        Some(())
    }

    fn cast_on_held(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let (obj, slot, com, spell) = (r.g2(), r.g2(), r.g2(), r.g2());
        let types = self.types.clone();
        if self.players[id].delayed || !types.interfaces.get(com as usize).is_some_and(usable) {
            return None;
        }
        self.spell(id, spell, ON_HELD)?;
        if !self.seen_inv(id, com)?.has_at(slot, obj) {
            return None;
        }
        let p = &mut self.players[id];
        (p.last_item, p.last_slot) = (obj, slot);
        self.clear_action(id);
        self.log(id, orders::MODERATOR, format!("Cast {} on {}", types.component_name(spell), types.objs.name(obj)));
        match self.scripts.find(OPHELDT, spell, -1).cloned() {
            Some(script) => self.play_new(id, &script, None, &[], true),
            None => {
                self.no_trigger(id, "opheldt", types.component_name(spell));
                self.players[id].message("Nothing interesting happens.");
            }
        }
        Some(())
    }

    fn use_on_held(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let [obj, slot, com, used, used_slot, used_com] = std::array::from_fn(|_| r.g2());
        let types = self.types.clone();
        if self.players[id].delayed || com != used_com || !types.interfaces.get(com as usize).is_some_and(usable) {
            return None;
        }
        let inv = self.seen_inv(id, com)?;
        if [slot, used_slot].iter().any(|&s| s as usize >= inv.size()) {
            return None;
        }
        if !inv.has_at(slot, obj) || !inv.has_at(used_slot, used) {
            self.players[id].move_click = false;
            self.clear_action(id);
            return None;
        }
        let p = &mut self.players[id];
        (p.last_item, p.last_slot, p.last_use_item, p.last_use_slot) = (obj, slot, used, used_slot);
        self.clear_action(id);
        let (t, u): (&ObjType, &ObjType) = (types.objs.at(obj), types.objs.at(used));
        if (t.members || u.members) && !self.config.members {
            self.players[id].message(MEMBERS_ONLY);
            return None;
        }
        // The script may be for either of them. It finds the one that it is for in the first place.
        let of_kind = |world: &World, obj: i32| world.scripts.find_exact(OPHELDU, obj, -1).cloned();
        let of_category = |world: &World, category: i32| world.scripts.find_exact(OPHELDU, -1, category).filter(|_| category != -1).cloned();
        let swap = |world: &mut World| {
            let p = &mut world.players[id];
            (p.last_item, p.last_use_item) = (p.last_use_item, p.last_item);
            (p.last_slot, p.last_use_slot) = (p.last_use_slot, p.last_slot);
        };
        let mut script = of_kind(self, obj);
        if script.is_none() {
            script = of_kind(self, used);
            swap(self);
        }
        if script.is_none() {
            script = of_category(self, t.category);
        }
        if script.is_none() && u.category != -1 {
            script = of_category(self, u.category);
            swap(self);
        }
        match script {
            Some(script) => self.play_new(id, &script, None, &[], true),
            None => {
                self.no_trigger(id, "opheldu", types.objs.name(obj));
                self.players[id].message("Nothing interesting happens.");
            }
        }
        Some(())
    }

    /// Runs the script of a component. Those of overlays cannot have the player to themselves.
    fn play_component(&mut self, id: PlayerId, trigger: i32, name: &str, com: i32) {
        let types = self.types.clone();
        let Some(c) = types.interfaces.get(com as usize) else { return };
        match self.scripts.find(trigger, com, -1).cloned() {
            Some(script) => self.play_new(id, &script, None, &[], !types.components[usize::from(c.layer)].overlay),
            None => self.no_trigger(id, name, types.component_name(com)),
        }
    }
    fn inv_button(&mut self, id: PlayerId, op: usize, r: &mut Reader) -> Option<()> {
        let (obj, slot, com) = (r.g2(), r.g2(), r.g2());
        self.types.interfaces.get(com as usize)?.iop[op].as_ref()?;
        if self.players[id].delayed || !self.seen_inv(id, com)?.has_at(slot, obj) {
            return None;
        }
        let p = &mut self.players[id];
        (p.last_item, p.last_slot) = (obj, slot);
        self.play_component(id, INV_BUTTON1 + op as i32, &format!("inv_button{}", op + 1), com);
        Some(())
    }
    fn drag(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let (com, slot, to) = (r.g2(), r.g2(), r.g2());
        // `swap` lets items be dragged, and `replace` says what that looks like.
        if !matches!(self.types.interfaces.get(com as usize)?.kind, Kind::Inv { swap, replace, .. } if swap || replace) {
            return None;
        }
        let inv = self.seen_inv(id, com)?;
        if to as usize >= inv.size() || slot as usize >= inv.size() || inv.get(slot as usize).is_none() {
            return None;
        }
        if self.players[id].delayed {
            // Puts it back where it was.
            let inv = self.shown_inv(id, com)?.clone();
            self.players[id].send_slots(com, &inv, [slot as usize, to as usize].into_iter());
            return None;
        }
        let p = &mut self.players[id];
        (p.last_slot, p.last_target_slot) = (slot, to);
        self.play_component(id, INV_BUTTOND, "inv_buttond", com);
        Some(())
    }
    fn button(&mut self, id: PlayerId, com: i32) -> Option<()> {
        if self.types.interfaces.get(com as usize)?.button == Button::None || !self.players[id].is_visible(&self.types, com) {
            return None;
        }
        let p = &mut self.players[id];
        p.last_com = com;
        if p.resume_buttons.contains(&com) {
            self.go_on(id, Status::PauseButton, None);
        } else {
            self.play_component(id, IF_BUTTON, "if_button", com);
        }
        Some(())
    }
    /// Goes on with a script that waits for this.
    fn go_on(&mut self, id: PlayerId, waiting: Status, answer: Option<i32>) -> Option<()> {
        let script = self.players[id].script.as_mut().filter(|s| s.status == waiting)?;
        if let Some(answer) = answer {
            script.context.last_int = answer;
        }
        self.resume(id);
        Some(())
    }

    // Other people

    fn is_muted(&self, id: PlayerId) -> bool {
        self.players[id].muted_until.is_some_and(|until| until > crate::now())
    }
    fn whisper(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let other = r.g8();
        let packed = r.gdata(r.remaining());
        if self.players[id].social_protect || packed.len() > 100 || self.is_muted(id) {
            return None;
        }
        let p = &mut self.players[id];
        let (name, staff, coord) = (p.name.clone(), p.staff, p.at.pack());
        if text::from_userhash(other) == "invalid_name" {
            self.ban("automated", &name, crate::now() + TWO_DAYS);
            return None;
        }
        p.social_protect = true;
        self.messages_sent += 1;
        let serial = (self.config.node << 24).wrapping_add(fastrand::i32(0..0xff) << 16).wrapping_add(self.messages_sent);
        self.orders.push(Order::PrivateChat { name, staff, id: serial, other, text: text::unpack_chat(packed), coord });
        Some(())
    }
    fn talk(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let (colour, effect) = (r.g1(), r.g1());
        let packed = r.gdata(r.remaining());
        if self.players[id].social_protect || colour > 11 || effect > 5 || packed.len() > 100 || self.is_muted(id) {
            return None;
        }
        let said = text::unpack_chat(packed);
        let heard = text::pack_chat(&self.words.filter(&said), 80);
        let p = &mut self.players[id];
        p.chat = Some((colour, effect, p.staff.min(2), heard));
        p.chat_log = Some(said);
        p.masks |= player_mask::CHAT;
        p.social_protect = true;
        Some(())
    }
    fn report(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let (offender, reason, mute) = (text::from_userhash(r.g8()), r.g1(), r.g1() == 1);
        let p = &self.players[id];
        if p.report_protect {
            return None;
        }
        let (name, staff, session, coord) = (p.name.clone(), p.staff, p.session.clone(), p.at.pack());
        if reason > 11 {
            self.ban("automated", &name, crate::now() + TWO_DAYS);
            return None;
        }
        if mute && staff > 0 && self.config.production {
            self.mute(&name, &offender, crate::now() + TWO_DAYS);
        }
        // Abusing bugs and macroing: how they use the mouse may tell.
        if matches!(reason, 3 | 6) && let Some(other) = self.player_named(&offender) {
            self.players[other].tracking.active = true;
        }
        self.orders.push(Order::Report { session, coord, offender, reason });
        let p = &mut self.players[id];
        p.message("Thank-you, your abuse report has been received");
        p.report_protect = true;
        Some(())
    }

    fn design(&mut self, id: PlayerId, r: &mut Reader) -> Option<()> {
        let gender = r.g1();
        let body: [i32; 7] = std::array::from_fn(|_| match r.g1() {
            255 => -1,
            part => part,
        });
        let colours: [i32; 5] = std::array::from_fn(|_| r.g1());
        if !self.players[id].allow_design || gender > 1 {
            return None;
        }
        for (i, &kit) in body.iter().enumerate() {
            let part = i as i32 + gender * 7;
            // Women have no beard.
            if part == 8 && kit == -1 {
                continue;
            }
            self.types.idks.get(kit).filter(|t| !t.disable && t.part == part)?;
        }
        if colours.iter().zip([12, 16, 16, 6, 8]).any(|(&c, count)| c >= count) {
            return None;
        }
        let p = &mut self.players[id];
        (p.data.gender, p.data.body, p.data.colours) = (gender, body, colours);
        p.rebuild_appearance(p.appearance_inv);
        Some(())
    }
}
