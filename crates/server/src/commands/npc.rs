//! Commands about npcs.

use super::{check, coord, duration, share, vis, within};
use crate::{
    npc::{Npc, Queued, mode},
    op::*,
    route::Area,
    stats,
    trigger::AI_QUEUE1,
    vm::{Outcome, Status, not_null, valid},
    walker::Target,
    world::{Filter, Run, World},
};

fn stat(v: i32) -> Outcome<usize> {
    within(v, 0, 5, "NpcStat").map(|v| v as usize)
}

impl World {
    pub(super) fn npc_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        let types = self.types.clone();
        match op {
            NPC_ADD => {
                let [at, kind, ticks] = s.many();
                let at = coord(at)?;
                check(&types.npcs, kind, "Npc")?;
                duration(ticks)?;
                let npc = Npc::new(&types, at, kind, false);
                let id = self.add_npc(npc, ticks).ok_or("[EntityList] no space for new entities")?;
                s.found(Target::Npc(id));
            }
            NPC_FINDUID => {
                let uid = s.int();
                s.find(self.npc_by_uid(uid).map(Target::Npc));
            }
            NPC_FINDEXACT => {
                let [at, kind] = s.many();
                let at = coord(at)?;
                check(&types.npcs, kind, "Npc")?;
                let here = |&id: &_| {
                    let npc: &Npc = &self.npcs[id];
                    npc.kind == kind && npc.at == at
                };
                s.find(self.search_all(Filter::zone(at)).into_iter().find(here).map(Target::Npc));
            }
            NPC_FIND | NPC_FINDALL | NPC_FINDCAT => {
                let [at, what, distance, sight] = s.many();
                let mut filter = Filter::new(coord(at)?, not_null(distance)?.max(0), vis(sight)?);
                if op == NPC_FINDCAT {
                    if !(0..types.categories.len() as i32).contains(&what) {
                        return Err(format!("An input for a Category type was not valid to use. Input was {what}."));
                    }
                    filter.category = what;
                } else {
                    filter.kind = check(&types.npcs, what, "Npc")?;
                }
                if op == NPC_FINDALL {
                    s.context.npc_search = Some(self.search(filter));
                } else {
                    s.find(self.closest(filter).map(Target::Npc));
                }
            }
            NPC_FINDALLANY | NPC_HUNT | NPC_HUNTALL => {
                let [at, distance, sight] = s.many();
                let mut filter = Filter::new(coord(at)?, not_null(distance)?.max(0), vis(sight)?);
                filter.attackable = op != NPC_FINDALLANY;
                if op == NPC_HUNT {
                    s.find(self.closest(filter).map(Target::Npc));
                } else {
                    s.context.npc_search = Some(self.search(filter));
                }
            }
            NPC_FINDALLZONE => {
                let at = coord(s.int())?;
                s.context.npc_search = Some(self.search(Filter::zone(at)));
            }
            NPC_FINDNEXT => {
                let next = s.context.npc_search.as_mut().map(|i| self.search_next(i)).transpose();
                let next = next.map_err(|e| format!("[NpcIterator] {e}"))?.flatten();
                s.find(next.map(Target::Npc));
            }
            _ => return self.active_npc_command(op, s),
        }
        Ok(())
    }

    fn active_npc_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        let types = self.types.clone();
        let tick = self.tick;
        let id = self.npc(s)?;
        let kind = self.npcs[id].kind;
        let t = valid(&types.npcs, kind, "Npc")?;
        let npc = &mut self.npcs[id];
        match op {
            NPC_ANIM => {
                let [seq, delay] = s.many();
                npc.play_anim(&types.seqs, seq, not_null(delay)?);
            }
            NPC_ARRIVEDELAY => {
                if npc.last_movement >= tick - 1 {
                    npc.delayed = true;
                    npc.delayed_until = tick + if npc.last_movement == tick - 1 { 1 } else { 2 };
                    s.status = Status::NpcSuspended;
                }
            }
            NPC_ATTACKRANGE => s.push(t.attackrange),
            NPC_BASESTAT => {
                let stat = stat(s.int())?;
                s.push(npc.base[stat]);
            }
            NPC_CATEGORY => s.push(t.category),
            NPC_CHANGETYPE | NPC_CHANGETYPE_KEEPALL => {
                let [kind, ticks] = s.many();
                check(&types.npcs, kind, "Npc")?;
                npc.change_kind(&types, kind, duration(ticks)?, op == NPC_CHANGETYPE);
            }
            NPC_COORD => s.push(npc.at.pack()),
            NPC_DAMAGE => {
                let [kind, amount] = s.many();
                npc.hit(not_null(amount)?, within(kind, 0, 2, "Hit")?);
            }
            NPC_DEL => self.remove_npc(id, t.respawnrate),
            NPC_DELAY => {
                npc.delayed_until = tick + 1 + not_null(s.int())?;
                npc.delayed = true;
                s.status = Status::NpcSuspended;
            }
            NPC_FACESQUARE => {
                let at = coord(s.int())?;
                npc.face_tile(at.x, at.z);
            }
            NPC_FINDHERO => {
                let hero = npc.heroes.first();
                s.find(hero.and_then(|h| self.player_by_hash(h)).map(Target::Player));
            }
            NPC_GETMODE => s.push(npc.op),
            NPC_HASOP => {
                let op = not_null(s.int())?;
                let name = usize::try_from(op - 1).ok().and_then(|i| t.ops.get(i)).and_then(Option::as_deref);
                s.push_bool(name.is_some_and(|n| !n.is_empty()));
            }
            NPC_HEROPOINTS => {
                let points = not_null(s.int())?;
                let hash = self.players[self.player(s)?].hash;
                self.npcs[id].heroes.add(hash, points);
            }
            NPC_INRANGE => s.push_bool(self.is_in_range(id)),
            NPC_DESTINATION => s.push(npc.path.first().map_or(npc.at.pack(), |&(x, z)| crate::coord::pack(npc.at.level, x, z))),
            NPC_NAME => s.push_str(t.name.as_deref().unwrap_or("null")),
            NPC_PARAM => {
                let param = s.int();
                s.param(&types, param, &t.params)?;
            }
            NPC_QUEUE => {
                let [queue, arg, delay] = s.many();
                not_null(delay)?;
                let queue = within(queue, 0, 19, "AIQueue")?;
                npc.queue.push(Queued { trigger: AI_QUEUE1 + queue - 1, arg, delay });
            }
            NPC_RANGE => {
                let at = coord(s.int())?;
                s.push(if at.level == npc.at.level { npc.area().distance(&Area::tile(at.x, at.z)) } else { -1 });
            }
            NPC_SAY => {
                let text = s.str();
                if !text.is_empty() {
                    npc.speak(text);
                }
            }
            NPC_SETHUNT => npc.hunt_range = not_null(s.int())?,
            NPC_SETHUNTMODE => {
                let hunt = s.int();
                npc.hunt_mode = if hunt == -1 { -1 } else { check(&types.hunts, hunt, "Hunt")? };
            }
            NPC_SETMODE => {
                let to = within(s.int(), mode::NULL, mode::APNPC5, "NpcMode")?;
                match to {
                    mode::NULL => {
                        npc.reset_defaults(&types);
                        return Ok(());
                    }
                    mode::NONE | mode::WANDER | mode::PATROL => {
                        npc.forget_target();
                        npc.op = to;
                        if to == mode::PATROL {
                            (npc.next_patrol, npc.stuck, npc.patrol_delay) = (0, 0, -1);
                        }
                        return Ok(());
                    }
                    _ => npc.op = to,
                }
                let c = &s.context;
                let target = match to {
                    mode::OPNPC1.. => c.npcs[1 - s.second() as usize].map(Target::Npc),
                    mode::OPOBJ1.. => c.objs[0].map(Target::Obj),
                    mode::OPLOC1.. => c.locs[0].map(Target::Loc),
                    _ => c.players[0].map(Target::Player),
                };
                match target {
                    Some(target) => drop(self.send_npc(id, target, to)),
                    None => npc.reset_defaults(&types),
                }
            }
            NPC_SETTIMER => npc.timer_interval = not_null(s.int())?,
            NPC_STAT => {
                let stat = stat(s.int())?;
                s.push(npc.levels[stat]);
            }
            NPC_STATADD | NPC_STATHEAL | NPC_STATSUB => {
                let [which, constant, percent] = s.many();
                let which = stat(which)?;
                let (base, now) = (npc.base[which], npc.levels[which]);
                let by = share(not_null(constant)?, not_null(percent)?, base);
                npc.levels[which] = match op {
                    NPC_STATADD => now.saturating_add(by).min(255),
                    NPC_STATSUB => now.saturating_sub(by).max(0),
                    _ => now.saturating_add(by).min(base),
                };
                if op == NPC_STATHEAL && which == stats::HITPOINTS && npc.levels[which] >= base {
                    npc.heroes.clear();
                }
            }
            NPC_TELE => {
                let to = coord(s.int())?;
                npc.teleport(&mut self.ground, to, false);
            }
            NPC_TYPE => s.push(kind),
            NPC_UID => s.push(npc.uid()),
            NPC_WALK => {
                let to = coord(s.int())?;
                npc.walk_to(to.x, to.z);
            }
            NPC_WALKTRIGGER => {
                let [queue, arg] = s.many();
                npc.walktrigger = within(queue, 0, 19, "AIQueue")? - 1;
                npc.walktrigger_arg = arg;
            }
            SPOTANIM_NPC => {
                let [spotanim, height, delay] = s.many();
                check(&types.spotanims, spotanim, "Spotanim")?;
                npc.play_spotanim(spotanim, not_null(height)?, not_null(delay)?);
            }
            _ => return Err("is not implemented".into()),
        }
        Ok(())
    }
}
