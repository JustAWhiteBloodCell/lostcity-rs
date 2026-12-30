//! Commands about locs and objs.

use super::{check, coord, duration, inv::add_to, stack, within};
use crate::{
    ground::{EVERYBODY, Form, ObjId},
    op::*,
    orders::{Goods, Wealth, deal},
    route::shape_layer,
    vm::{Outcome, valid},
    walker::Target,
    world::{Filter, Run, World},
};

impl World {
    pub(super) fn loc_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        match op {
            LOC_ADD => {
                let [at, kind, angle, shape, ticks] = s.many();
                let at = coord(at)?;
                check(&self.types.locs, kind, "Loc")?;
                within(angle, 0, 3, "LocAngle")?;
                within(shape, 0, 22, "LocShape")?;
                duration(ticks)?;
                let form = Form { kind, shape, angle };
                let same = |&id: &_| {
                    let loc = &self.ground.locs[id];
                    loc.at == at && shape_layer(loc.form.shape) == shape_layer(shape)
                };
                let there = self.ground.all_locs_in(at.zone()).find(same);
                let id = match there {
                    Some(id) => {
                        self.ground.change_loc(id, form, ticks);
                        id
                    }
                    None => self.ground.add_loc(at, form, ticks),
                };
                s.found(Target::Loc(id));
            }
            LOC_FIND => {
                let [at, kind] = s.many();
                check(&self.types.locs, kind, "Loc")?;
                s.find(self.ground.find_loc(coord(at)?, kind).map(Target::Loc));
            }
            LOC_FINDALLZONE => {
                let at = coord(s.int())?;
                s.context.loc_search = Some(self.search(Filter::zone(at)));
            }
            LOC_FINDNEXT => {
                let next = s.context.loc_search.as_mut().map(|i| self.search_next(i)).transpose();
                let next = next.map_err(|e| format!("[LocIterator] {e}"))?.flatten();
                s.find(next.map(Target::Loc));
            }
            _ => {
                let id = self.loc(s)?;
                let (at, form) = (self.ground.locs[id].at, self.ground.locs[id].form);
                let t = valid(&self.types.locs, form.kind, "Loc")?;
                match op {
                    LOC_ANGLE => s.push(form.angle),
                    LOC_ANIM => {
                        let seq = check(&self.types.seqs, s.int(), "Seq")?;
                        self.ground.anim_loc(id, seq);
                    }
                    LOC_CATEGORY => s.push(t.category),
                    LOC_CHANGE => {
                        let [kind, ticks] = s.many();
                        duration(ticks)?;
                        check(&self.types.locs, kind, "Loc")?;
                        self.ground.change_loc(id, Form { kind, ..form }, ticks);
                    }
                    LOC_COORD => s.push(at.pack()),
                    LOC_DEL => {
                        let ticks = duration(s.int())?;
                        self.ground.remove_loc(id, ticks);
                    }
                    LOC_NAME => s.push_str(t.name.as_deref().unwrap_or("null")),
                    LOC_PARAM => {
                        let param = s.int();
                        s.param(&self.types, param, &t.params)?;
                    }
                    LOC_SHAPE => s.push(form.shape),
                    LOC_TYPE => s.push(form.kind),
                    _ => return Err("is not implemented".into()),
                }
            }
        }
        Ok(())
    }

    /// Drops items on the ground: one by one, unless they stack.
    pub(super) fn drop_items(&mut self, at: crate::coord::Coord, kind: i32, count: i32, receiver: i64, ticks: i32) -> Option<ObjId> {
        if self.types.objs.at(kind).stackable && count > 1 {
            return Some(self.ground.add_obj(at, kind, count, receiver, ticks));
        }
        (0..count).map(|_| self.ground.add_obj(at, kind, 1, receiver, ticks)).last()
    }

    pub(super) fn obj_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        match op {
            OBJ_ADD | OBJ_ADDALL => {
                let [at, kind, count, ticks] = s.many();
                if kind == -1 || count == -1 {
                    return Ok(());
                }
                let t = valid(&self.types.objs, kind, "Obj")?;
                duration(ticks)?;
                let at = coord(at)?;
                stack(count)?;
                if t.dummyitem != 0 {
                    return Err(format!("attempted to add dummy item: {}", self.types.objs.name(kind)));
                }
                if t.members && !self.config.members {
                    return Ok(());
                }
                let receiver = if op == OBJ_ADD { self.players[self.player(s)?].hash } else { EVERYBODY };
                if let Some(id) = self.drop_items(at, kind, count, receiver, ticks) {
                    s.found(Target::Obj(id));
                }
            }
            OBJ_FIND => {
                let [at, kind] = s.many();
                check(&self.types.objs, kind, "Obj")?;
                let hash = self.players[self.player(s)?].hash;
                s.find(self.ground.find_obj(coord(at)?, kind, hash).map(Target::Obj));
            }
            OBJ_FINDALLZONE => {
                let at = coord(s.int())?;
                s.context.obj_search = Some(self.search(Filter::zone(at)));
            }
            OBJ_FINDNEXT => {
                let next = s.context.obj_search.as_mut().map(|i| self.search_next(i)).transpose();
                let next = next.map_err(|e| format!("[ObjIterator] {e}"))?.flatten();
                s.find(next.map(Target::Obj));
            }
            _ => {
                let types = self.types.clone();
                let id = self.obj(s)?;
                let obj = &self.ground.objs[id];
                let (at, kind, count, fixed) = (obj.at, obj.kind, obj.count, obj.is_fixed());
                let t = valid(&types.objs, kind, "Obj")?;
                match op {
                    OBJ_COORD => s.push(at.pack()),
                    OBJ_COUNT => {
                        let hash = self.players[self.player(s)?].hash;
                        s.push(if obj.is_for(hash) { count } else { 0 });
                    }
                    OBJ_DEL => self.ground.remove_obj(id, t.respawnrate),
                    OBJ_NAME => s.push_str(t.name.as_deref().unwrap_or(types.objs.name(kind))),
                    OBJ_PARAM => {
                        let param = s.int();
                        s.param(&types, param, &t.params)?;
                    }
                    OBJ_TAKEITEM => {
                        let inv = check(&types.invs, s.int(), "Inv")?;
                        let player = self.player(s)?;
                        if !obj.is_for(self.players[player].hash) {
                            return Ok(());
                        }
                        add_to(self, player, inv, kind, count)?;
                        let items = vec![Goods { id: Some(kind), name: types.objs.name(kind).into(), count }];
                        self.log_wealth(player, Wealth { kind: deal::PICKUP, items, value: count as i64 * t.cost as i64, ..Default::default() });
                        self.ground.remove_obj(id, if fixed { t.respawnrate } else { 0 });
                    }
                    OBJ_TYPE => s.push(kind),
                    _ => return Err("is not implemented".into()),
                }
            }
        }
        Ok(())
    }
}
