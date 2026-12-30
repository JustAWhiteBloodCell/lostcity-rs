//! Commands about inventories.

use super::{check, coord, duration, stack};
use crate::{
    ground::EVERYBODY,
    inventory::{Inventory, Item},
    op::*,
    orders::{Goods, Wealth, deal},
    types::{ObjType, Scope, Types, Val},
    vm::{Outcome, not_null, valid},
    walker::{PlayerId, Target},
    world::{Run, World, pointer},
};

/// How long what does not fit lies on the ground.
const OVERFLOW: i32 = 200;

/// What a param says about each item in an inventory, or in each of a stack, added up.
pub fn total_param(types: &Types, inv: &Inventory, param: i32, stacks: bool) -> i32 {
    let Some(t) = types.params.get(param) else { return 0 };
    inv.items().fold(0i32, |total, item| {
        let value = types.objs.get(item.obj).map_or(0, |o| if let Val::Int(v) = t.of(param, &o.params) { v } else { 0 });
        total.wrapping_add(if stacks { value.wrapping_mul(item.count) } else { value })
    })
}
pub fn total_category(types: &Types, inv: &Inventory, category: i32) -> i32 {
    inv.items().filter(|i| types.objs.at(i.obj).category == category).fold(0, |total, i| total.wrapping_add(i.count))
}

fn of(world: &mut World, player: PlayerId, inv: i32) -> Outcome<&mut Inventory> {
    world.inv(player, inv).ok_or_else(|| format!("Invalid inventory type: {inv}"))
}
/// Adds items and returns how many did fit.
pub(super) fn add_to(world: &mut World, player: PlayerId, inv: i32, obj: i32, count: i32) -> Outcome<i32> {
    let types = world.types.clone();
    Ok(of(world, player, inv)?.add(&types, obj, count))
}
fn take_from(world: &mut World, player: PlayerId, inv: i32, obj: i32, count: i32, begin: usize) -> Outcome<i32> {
    let types = world.types.clone();
    Ok(of(world, player, inv)?.remove(&types, obj, count, begin))
}
fn slot_in(inv: &Inventory, slot: i32) -> Outcome<usize> {
    usize::try_from(slot).ok().filter(|&s| s < inv.size()).ok_or_else(|| format!("Invalid slot: {slot}"))
}

fn plain(types: &Types, id: i32) -> (i32, &ObjType) {
    (id, types.objs.at(id))
}

/// A list of goods with those of a kind together, and what they are worth.
fn list(types: &Types, items: impl Iterator<Item = Item>) -> (Vec<Goods>, i64) {
    let (mut goods, mut value) = (Vec::<Goods>::new(), 0);
    for item in items {
        let (id, t) = plain(types, item.obj);
        value += t.cost as i64 * item.count as i64;
        match goods.iter_mut().find(|g| g.id == Some(id)) {
            Some(same) => same.count = same.count.wrapping_add(item.count),
            None => goods.push(Goods { id: Some(id), name: types.objs.name(id).into(), count: item.count }),
        }
    }
    (goods, value)
}

impl World {
    /// Scripts may only change what belongs to a player while they have that player to themselves.
    fn may_change(&self, s: &Run, nth: usize, inv: i32, scope_of: i32, word: &str) -> Outcome {
        let t = valid(&self.types.invs, inv, "Inv")?;
        // Whether the destination is shared has always been read from where things come from.
        let shared = valid(&self.types.invs, scope_of, "Inv")?.scope == Scope::Shared;
        if t.protect && !shared && !s.context.has(pointer::PROTECTED, nth) {
            return Err(format!("{word} requires protected access: {}", self.types.invs.name(inv)));
        }
        Ok(())
    }
    /// Lays what did not fit at a player's feet.
    fn spill(&mut self, player: PlayerId, obj: i32, count: i32) {
        let (at, hash) = (self.players[player].at, self.players[player].hash);
        self.drop_items(at, obj, count, hash, OVERFLOW);
    }
    fn is_dummy_misplaced(&self, inv: i32, obj: i32) -> Outcome {
        if self.types.objs.at(obj).dummyitem != 0 && !self.types.invs.at(inv).dummyinv {
            return Err(format!("dummyitem in non-dummyinv: {} -> {}", self.types.objs.name(obj), self.types.invs.name(inv)));
        }
        Ok(())
    }
    /// How many of some items would not fit if only `size` slots were used.
    fn lacking(&mut self, player: PlayerId, inv: i32, obj: i32, count: i32, size: i32) -> Outcome<i32> {
        let types = self.types.clone();
        let t = types.objs.at(obj);
        let held = of(self, player, inv)?;
        if t.certtemplate >= 0 && t.certlink >= 0 || held.stacks(&types, obj) {
            let stocked = types.invs.at(inv).stock.iter().any(|s| s.obj == obj);
            let total = held.total(obj);
            return Ok(if total == 0 && held.free() == 0 && !stocked { count } else { (count as i64 - (i32::MAX - total) as i64).max(0) as i32 });
        }
        Ok((count - (held.free() - (held.size() as i32 - size))).max(0))
    }

    pub(super) fn inv_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        let types = self.types.clone();
        match op {
            INV_ALLSTOCK => {
                let inv = s.int();
                s.push_bool(valid(&types.invs, inv, "Inv")?.allstock);
            }
            INV_SIZE => {
                let inv = s.int();
                s.push(valid(&types.invs, inv, "Inv")?.size);
            }
            INV_DEBUGNAME => {
                let inv = check(&types.invs, s.int(), "Inv")?;
                s.push_str(types.invs.name(inv));
            }
            INV_STOCKBASE => {
                let [inv, obj] = s.many();
                check(&types.objs, obj, "Obj")?;
                let stock = valid(&types.invs, inv, "Inv")?.stock.iter().find(|s| s.obj == obj);
                s.push(stock.map_or(-1, |s| s.count));
            }
            BOTH_MOVEINV => self.move_inv(s)?,
            BOTH_DROPSLOT => self.drop_slot_for_other(s)?,
            _ => {
                let player = self.player(s)?;
                self.own_inv_command(op, s, player)?;
            }
        }
        Ok(())
    }

    fn own_inv_command(&mut self, op: u16, s: &mut Run, player: PlayerId) -> Outcome {
        let types = self.types.clone();
        let nth = s.second() as usize;
        let (at, hash) = (self.players[player].at, self.players[player].hash);
        match op {
            INV_ADD => {
                let [inv, obj, count] = s.many();
                check(&types.invs, inv, "Inv")?;
                check(&types.objs, obj, "Obj")?;
                stack(count)?;
                self.may_change(s, nth, inv, inv, "$inv")?;
                self.is_dummy_misplaced(inv, obj)?;
                let left = count - add_to(self, player, inv, obj, count)?;
                self.spill(player, obj, left);
            }
            INV_CHANGESLOT => {
                let [inv, find, replace, count] = s.many();
                self.may_change(s, nth, inv, inv, "$inv")?;
                check(&types.objs, find, "Obj")?;
                check(&types.objs, replace, "Obj")?;
                let inv = of(self, player, inv)?;
                if let Some(slot) = inv.slots().iter().position(|i| i.is_some_and(|i| i.obj == find)) {
                    inv.set(slot, Some(Item { obj: replace, count }));
                }
            }
            INV_CLEAR => {
                let inv = s.int();
                self.may_change(s, nth, inv, inv, "$inv")?;
                of(self, player, inv)?.clear();
            }
            INV_DEL => {
                let [inv, obj, count] = s.many();
                check(&types.invs, inv, "Inv")?;
                check(&types.objs, obj, "Obj")?;
                stack(count)?;
                self.may_change(s, nth, inv, inv, "$inv")?;
                take_from(self, player, inv, obj, count, 0)?;
            }
            INV_DELSLOT => {
                let [inv, slot] = s.many();
                self.may_change(s, nth, inv, inv, "$inv")?;
                let inv = of(self, player, inv)?;
                let slot = slot_in(inv, slot)?;
                if inv.get(slot).is_some() {
                    inv.set(slot, None);
                }
            }
            INV_DROPITEM | INV_DROPITEM_DELAYED => {
                let delay = if op == INV_DROPITEM_DELAYED { s.int() } else { 0 };
                let [inv, to, obj, count, ticks] = s.many();
                let to = coord(to)?;
                check(&types.invs, inv, "Inv")?;
                check(&types.objs, obj, "Obj")?;
                stack(count)?;
                duration(ticks)?;
                self.may_change(s, nth, inv, inv, "$inv")?;
                let count = take_from(self, player, inv, obj, count, 0)?;
                if count == 0 {
                    return Ok(());
                }
                if op == INV_DROPITEM_DELAYED {
                    self.drop_later(to, obj, count, hash, ticks, delay);
                } else {
                    let id = self.ground.add_obj(to, obj, count, hash, ticks);
                    s.found(Target::Obj(id));
                }
            }
            INV_DROPSLOT => {
                let [inv, to, slot, ticks] = s.many();
                duration(ticks)?;
                let to = coord(to)?;
                self.may_change(s, nth, inv, inv, "$inv")?;
                let held = of(self, player, inv)?;
                let slot = slot_in(held, slot)?;
                let item = held.get(slot).ok_or("$slot is empty")?;
                if types.invs.at(inv).scope == Scope::Perm {
                    let (items, value) = list(&types, std::iter::once(item));
                    self.log_wealth(player, Wealth { kind: deal::DROP, items, value, ..Default::default() });
                }
                let count = take_from(self, player, inv, item.obj, item.count, slot)?;
                if let Some(id) = self.drop_items(to, item.obj, count, hash, ticks) {
                    s.found(Target::Obj(id));
                }
            }
            INV_DROPALL => {
                let [inv, to, ticks] = s.many();
                duration(ticks)?;
                let to = coord(to)?;
                self.may_change(s, nth, inv, inv, "$inv")?;
                let held = of(self, player, inv)?;
                let all: Vec<Item> = held.items().collect();
                (0..held.size()).filter(|&slot| held.get(slot).is_some()).collect::<Vec<_>>().into_iter().for_each(|slot| held.set(slot, None));
                for item in &all {
                    let receiver = if types.objs.at(item.obj).tradeable { EVERYBODY } else { hash };
                    self.ground.add_obj(to, item.obj, item.count, receiver, ticks);
                }
                if types.invs.at(inv).scope == Scope::Perm && !all.is_empty() {
                    let (items, value) = list(&types, all.into_iter());
                    self.log_wealth(player, Wealth { kind: deal::DEATH, items, value, ..Default::default() });
                }
            }
            INV_FREESPACE => {
                let inv = check(&types.invs, s.int(), "Inv")?;
                s.push(of(self, player, inv)?.free());
            }
            INV_GETNUM | INV_GETOBJ => {
                let [inv, slot] = s.many();
                check(&types.invs, inv, "Inv")?;
                let inv = of(self, player, inv)?;
                let item = inv.get(slot_in(inv, slot)?);
                s.push(if op == INV_GETNUM { item.map_or(0, |i| i.count) } else { item.map_or(-1, |i| i.obj) });
            }
            INV_ITEMSPACE | INV_ITEMSPACE2 => {
                let [inv, obj, count, size] = s.many();
                if count == 0 {
                    s.push(0);
                    return Ok(());
                }
                let room = valid(&types.invs, inv, "Inv")?.size;
                check(&types.objs, obj, "Obj")?;
                stack(count)?;
                if op == INV_ITEMSPACE && !(0..=room).contains(&size) {
                    return Err(format!("$count is out of range: {count}"));
                }
                let lacking = self.lacking(player, inv, obj, count, size)?;
                s.push(if op == INV_ITEMSPACE { (lacking == 0) as i32 } else { lacking });
            }
            INV_MOVEFROMSLOT => {
                let [from, to, slot] = s.many();
                self.may_change(s, nth, from, from, "$inv")?;
                self.may_change(s, nth, to, from, "$inv")?;
                let held = of(self, player, from)?;
                let slot = slot_in(held, slot)?;
                let item = held.get(slot).ok_or_else(|| {
                    format!("invMoveFromSlot: Invalid from obj was null. This means the obj does not exist at this slot: {slot}")
                })?;
                held.set(slot, None);
                let left = item.count - add_to(self, player, to, item.obj, item.count)?;
                self.spill(player, item.obj, left);
            }
            INV_MOVETOSLOT => {
                let [from, to, from_slot, to_slot] = s.many();
                self.may_change(s, nth, from, from, "$inv")?;
                self.may_change(s, nth, to, from, "$inv")?;
                let held = of(self, player, from)?;
                let from_slot = slot_in(held, from_slot)?;
                let item = held.get(from_slot);
                let held = of(self, player, to)?;
                let to_slot = slot_in(held, to_slot)?;
                let other = held.get(to_slot);
                held.set(to_slot, item);
                of(self, player, from)?.set(from_slot, other);
            }
            INV_MOVEITEM | INV_MOVEITEM_CERT | INV_MOVEITEM_UNCERT => {
                let [from, to, obj, count] = s.many();
                let t = valid(&types.objs, obj, "Obj")?;
                stack(count)?;
                self.may_change(s, nth, from, from, "$inv")?;
                self.may_change(s, nth, to, from, "$inv")?;
                let moved = take_from(self, player, from, obj, count, 0)?;
                if moved == 0 {
                    return Ok(());
                }
                let becomes = match op {
                    INV_MOVEITEM_CERT if t.certtemplate == -1 && t.certlink >= 0 => t.certlink,
                    INV_MOVEITEM_UNCERT if t.certtemplate >= 0 && t.certlink >= 0 => t.certlink,
                    _ => obj,
                };
                let left = count - add_to(self, player, to, becomes, moved)?;
                match op {
                    INV_MOVEITEM => self.spill(player, obj, left),
                    INV_MOVEITEM_CERT if left > 0 => drop(self.ground.add_obj(at, becomes, left, hash, OVERFLOW)),
                    _ => {}
                }
            }
            INV_SETSLOT => {
                let [inv, slot, obj, count] = s.many();
                check(&types.invs, inv, "Inv")?;
                check(&types.objs, obj, "Obj")?;
                stack(count)?;
                self.may_change(s, nth, inv, inv, "$inv")?;
                self.is_dummy_misplaced(inv, obj)?;
                let inv = of(self, player, inv)?;
                let slot = slot_in(inv, slot)?;
                inv.set(slot, Some(Item { obj, count }));
            }
            INV_TOTAL => {
                let [inv, obj] = s.many();
                check(&types.invs, inv, "Inv")?;
                let total = if obj == -1 { 0 } else { of(self, player, inv)?.total(obj) };
                s.push(total);
            }
            INV_TOTALCAT => {
                let [inv, category] = s.many();
                check(&types.invs, inv, "Inv")?;
                if !(0..types.categories.len() as i32).contains(&category) {
                    return Err(format!("An input for a Category type was not valid to use. Input was {category}."));
                }
                s.push(total_category(&types, of(self, player, inv)?, category));
            }
            INV_TOTALPARAM | INV_TOTALPARAM_STACK => {
                let [inv, param] = s.many();
                s.push(total_param(&types, of(self, player, inv)?, param, op == INV_TOTALPARAM_STACK));
            }
            INV_TRANSMIT | INVOTHER_TRANSMIT => {
                let [inv, com] = s.many();
                let owner = if op == INVOTHER_TRANSMIT { not_null(s.int())? } else { self.players[player].uid };
                let shared = valid(&types.invs, inv, "Inv")?.scope == Scope::Shared;
                self.players[player].show_inv(inv, not_null(com)?, if shared { -1 } else { owner });
            }
            INV_STOPTRANSMIT => {
                let com = not_null(s.int())?;
                self.players[player].stop_showing(com);
            }
            _ => return Err("is not implemented".into()),
        }
        Ok(())
    }

    /// Who gives and who takes in a command about two players.
    fn both(&self, s: &Run) -> Outcome<(PlayerId, PlayerId)> {
        let nth = s.second() as usize;
        let get = |nth: usize| self.nth_player(s, nth).map_err(|_| "player is null".to_string());
        Ok((get(nth)?, get(1 - nth)?))
    }

    fn move_inv(&mut self, s: &mut Run) -> Outcome {
        let types = self.types.clone();
        let nth = s.second() as usize;
        let [from, to] = s.many();
        check(&types.invs, from, "Inv")?;
        check(&types.invs, to, "Inv")?;
        let (giver, taker) = self.both(s)?;
        self.may_change(s, nth, from, from, "$from_inv")?;
        self.may_change(s, 1 - nth, to, from, "$to_inv")?;
        let mut all = Vec::new();
        for slot in 0..of(self, giver, from)?.size() {
            let held = of(self, giver, from)?;
            let Some(item) = held.get(slot) else { continue };
            held.set(slot, None);
            let left = item.count - add_to(self, taker, to, item.obj, item.count)?;
            self.spill(taker, item.obj, left);
            all.push(item);
        }
        let (items, value) = list(&types, all.into_iter());
        let recipient = Some(self.players[taker].session.clone());
        if types.invs.name(from) == "dueloffer" {
            if !items.is_empty() {
                self.log_wealth(giver, Wealth { kind: deal::STAKE, items, value, recipient, ..Default::default() });
            }
        } else if nth == 0 {
            let other: Vec<Item> = of(self, taker, from)?.items().collect();
            let (other, other_value) = list(&types, other.into_iter());
            if !items.is_empty() || !other.is_empty() {
                let event = Wealth { kind: deal::TRADE, items, value, recipient, recipient_items: Some(other), recipient_value: Some(other_value), ..Default::default() };
                self.log_wealth(giver, event);
            }
        }
        Ok(())
    }

    /// Drops something of one player for another to take.
    fn drop_slot_for_other(&mut self, s: &mut Run) -> Outcome {
        let types = self.types.clone();
        let nth = s.second() as usize;
        let [inv, to, slot, ticks] = s.many();
        let scope = valid(&types.invs, inv, "Inv")?.scope;
        duration(ticks)?;
        let to = coord(to)?;
        let (giver, taker) = self.both(s)?;
        self.may_change(s, nth, inv, inv, "inv")?;
        let held = of(self, giver, inv)?;
        let slot = slot_in(held, slot)?;
        let item = held.get(slot).ok_or("$slot is empty")?;
        if scope == Scope::Perm {
            let (items, value) = list(&types, std::iter::once(item));
            let recipient = Some(self.players[taker].session.clone());
            self.log_wealth(giver, Wealth { kind: deal::PVP, items, value, recipient, ..Default::default() });
        }
        let count = take_from(self, giver, inv, item.obj, item.count, slot)?;
        if count > 0 {
            let receiver = if types.objs.at(item.obj).tradeable { taker } else { giver };
            self.ground.add_obj(to, item.obj, count, self.players[receiver].hash, ticks);
        }
        Ok(())
    }
}
