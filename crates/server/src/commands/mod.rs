//! The commands of scripts that touch the world.

pub mod inv;
mod npc;
mod player;
mod scenery;
mod server;

use crate::{
    coord::Coord,
    ground::{LocId, ObjId},
    op::*,
    types::{Table, Vis, kind},
    vm::{Host, Outcome, State, to_int, valid},
    walker::{NpcId, PlayerId, Target},
    world::{Ctx, Run, World, pointer},
};

/// A number within limits, or the original's words for one that is not.
pub fn within(v: i32, low: i32, high: i32, what: &str) -> Outcome<i32> {
    if (low..=high).contains(&v) { Ok(v) } else { Err(format!("An input for a {what} was out of range. Range should be: {low} to {high}. Input was {v}.")) }
}
pub fn coord(v: i32) -> Outcome<Coord> {
    within(v, 0, i32::MAX, "Coord").map(Coord::unpack)
}
pub fn duration(v: i32) -> Outcome<i32> {
    within(v, 1, i32::MAX, "Duration")
}
pub fn stack(v: i32) -> Outcome<i32> {
    within(v, 1, i32::MAX, "ObjStack")
}
fn vis(v: i32) -> Outcome<Vis> {
    Vis::from_int(v).ok_or_else(|| format!("An input for a HuntVis was out of range. Range should be: 0 to 2. Input was {v}."))
}
/// `constant` and so much of `base`.
fn share(constant: i32, percent: i32, base: i32) -> i32 {
    to_int(f64::from(constant) + f64::from(base) * f64::from(percent) / 100.0)
}

impl State<Ctx> {
    fn nth(&self) -> usize {
        self.second() as usize
    }
    /// Makes something the one that the script is about from now on.
    fn found(&mut self, target: Target) {
        let nth = self.nth();
        self.context.set(target, nth);
    }
    /// The same, saying whether there was anything.
    fn find(&mut self, target: Option<Target>) {
        if let Some(target) = target {
            self.found(target);
        }
        self.push_bool(target.is_some());
    }
    fn protected(&self) -> bool {
        self.context.has(pointer::PROTECTED, self.nth())
    }
}

impl World {
    fn player(&self, s: &Run) -> Outcome<PlayerId> {
        self.nth_player(s, s.nth())
    }
    fn nth_player(&self, s: &Run, nth: usize) -> Outcome<PlayerId> {
        s.context.players[nth].filter(|&p| self.players.get(p).is_some()).ok_or_else(|| "Attempt to access null active_player".into())
    }
    fn npc(&self, s: &Run) -> Outcome<NpcId> {
        s.context.npcs[s.nth()].filter(|&n| self.npcs.get(n).is_some()).ok_or_else(|| "Attempt to access null active_npc".into())
    }
    fn loc(&self, s: &Run) -> Outcome<LocId> {
        s.context.locs[s.nth()].filter(|&l| self.ground.locs.get(l).is_some()).ok_or_else(|| "Attempt to access null active_loc".into())
    }
    fn obj(&self, s: &Run) -> Outcome<ObjId> {
        s.context.objs[s.nth()].filter(|&o| self.ground.objs.get(o).is_some()).ok_or_else(|| "Attempt to access null active_obj".into())
    }

    fn variable(&mut self, op: u16, s: &mut Run) -> Outcome {
        let id = s.operand() & 0xffff;
        let nth = (s.operand() >> 16 & 1) as usize;
        let types = self.types.clone();
        let whose = |what: &str| format!("No {} active_{what}.", ["primary", "secondary"][nth]);
        match op {
            PUSH_VARP | POP_VARP | PUSH_VARBIT | POP_VARBIT => {
                let p = self.nth_player(s, nth).map_err(|_| whose("player"))?;
                let varbit = matches!(op, PUSH_VARBIT | POP_VARBIT);
                let (varp, name) = if varbit {
                    (valid(&types.varbits, id, "Varbit")?.varp, types.varbits.name(id))
                } else {
                    (id, types.varps.name(id))
                };
                let t = valid(&types.varps, varp, "Varp")?;
                if matches!(op, POP_VARP | POP_VARBIT) && t.protect && !s.context.has(pointer::PROTECTED, nth) {
                    return Err(format!("%{name} requires protected access"));
                }
                let p = &mut self.players[p];
                let text = t.kind == kind::STRING;
                match op {
                    PUSH_VARBIT => s.push(p.varbit(&types, id)),
                    POP_VARBIT => p.set_varbit(&types, id, s.int()),
                    PUSH_VARP if text => s.push_str(p.var_texts.get(&id).cloned().unwrap_or_default()),
                    PUSH_VARP => s.push(p.var(id)),
                    _ if text => drop(p.var_texts.insert(id, s.str())),
                    _ => p.set_var(&types, id, s.int()),
                }
            }
            PUSH_VARN | POP_VARN => {
                let npc = s.context.npcs[nth].and_then(|n| self.npcs.get_mut(n)).ok_or_else(|| whose("npc"))?;
                let text = valid(&types.varns, id, "Varn")?.kind == kind::STRING;
                match op == PUSH_VARN {
                    true if text => s.push_str(npc.var_texts.get(&id).cloned().unwrap_or_default()),
                    true => s.push(npc.vars[id as usize]),
                    false if text => drop(npc.var_texts.insert(id, s.str())),
                    false => npc.vars[id as usize] = s.int(),
                }
            }
            _ => {
                let text = valid(&types.varss, id, "Vars")?.kind == kind::STRING;
                match op == PUSH_VARS {
                    true if text => s.push_str(self.var_texts.get(&id).cloned().unwrap_or_default()),
                    true => s.push(self.vars[id as usize]),
                    false if text => drop(self.var_texts.insert(id, s.str())),
                    false => self.vars[id as usize] = s.int(),
                }
            }
        }
        Ok(())
    }
}

impl Host for World {
    type Context = Ctx;
    fn command(&mut self, op: u16, s: &mut Run) -> Outcome {
        match op {
            PUSH_VARP | POP_VARP | PUSH_VARBIT | POP_VARBIT | PUSH_VARN | POP_VARN | PUSH_VARS | POP_VARS => self.variable(op, s),
            COORDX..=MIDI_LENGTH | PROJANIM_PL | PROJANIM_NPC => self.server_command(op, s),
            TEXT_GENDER | AFK_EVENT..=WEIGHT => self.player_command(op, s),
            NPC_ADD..=SPOTANIM_NPC => self.npc_command(op, s),
            LOC_ADD..=LOC_TYPE => self.loc_command(op, s),
            OBJ_ADD..=OBJ_TYPE => self.obj_command(op, s),
            BOTH_DROPSLOT..=INVOTHER_TRANSMIT => self.inv_command(op, s),
            _ => Err("is not implemented".into()),
        }
    }
}

/// Checks that an id is known when nothing about it is needed.
fn check<T>(table: &Table<T>, id: i32, what: &str) -> Outcome<i32> {
    valid(table, id, what).map(|_| id)
}
