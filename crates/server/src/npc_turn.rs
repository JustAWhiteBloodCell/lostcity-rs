//! What a creature does in a tick.

use crate::{
    coord::{self, Coord, fine},
    npc::{is_op, mode, trigger_of},
    route::{Area, Terrain},
    trigger,
    types::{Carries, HuntType, MoveRestrict, Prey, Val},
    vm::Status,
    walker::{NpcId, Pathing, Speed, Target},
    world::{Filter, World},
};

impl World {
    pub(crate) fn npc_turn(&mut self, id: NpcId) {
        let tick = self.tick;
        let npc = &mut self.npcs[id];
        if npc.active {
            if npc.delayed && tick >= npc.delayed_until {
                npc.delayed = false;
            }
            if !npc.delayed
                && npc.script.as_ref().is_some_and(|s| s.status == Status::NpcSuspended)
                && let Some(run) = npc.script.take()
            {
                self.play_npc(id, run);
            }
        }
        let npc = &mut self.npcs[id];
        if !npc.delayed {
            npc.life = npc.life.wrapping_sub(1);
            if npc.life == 0 {
                self.npc_life_over(id);
            }
        }
        if !self.npcs[id].is_valid() {
            return;
        }
        let types = self.types.clone();
        let npc = &self.npcs[id];
        if let Some(hunt) = types.hunts.get(npc.hunt_mode)
            && (!hunt.pause_when_alone || npc.observers > 0 || hunt.prey == Prey::Player)
        {
            if hunt.prey != Prey::Player {
                self.hunt(id);
            }
            self.npcs[id].hunt_clock += 1;
        }
        self.take_prey(id);
        self.npcs[id].regenerate(&types);
        self.npc_timer(id);
        self.npc_queue(id);
        self.npc_move(id);

        let target = self.npcs[id].target;
        if let Some(target) = target.filter(|t| t.is_mobile()) {
            let area = self.spot(target).area;
            self.npcs[id].focus(fine(area.x, area.width), fine(area.z, area.length), false);
        }
        let face = self.face_of(target);
        let npc = &mut self.npcs[id];
        npc.face_scenery();
        npc.set_face_entity(face);
        npc.check_distance();
    }

    /// It comes back, turns back, or goes.
    fn npc_life_over(&mut self, id: NpcId) {
        let npc = &mut self.npcs[id];
        if !npc.fixed {
            self.remove_npc(id, -1);
            self.despawned(id);
        } else if !npc.active {
            self.enter_npc(id, -1);
        } else if npc.reset_on_revert {
            self.remove_npc(id, -1);
            self.enter_npc(id, -1);
        } else {
            npc.kind = npc.base_kind;
            npc.masks |= crate::walker::npc_mask::CHANGE_TYPE;
        }
    }

    // Hunting

    pub(crate) fn hunt(&mut self, id: NpcId) {
        let types = self.types.clone();
        let npc = &mut self.npcs[id];
        npc.hunt_target = None;
        let Some(hunt) = types.hunts.get(npc.hunt_mode) else { return };
        if npc.hunt_clock < hunt.rate - 1 || hunt.prey == Prey::Off || npc.hunt_range < 1 {
            return;
        }
        let kind = match hunt.prey {
            Prey::Npc => hunt.npc,
            Prey::Obj => hunt.obj,
            Prey::Loc => hunt.loc,
            _ => -1,
        };
        let filter = Filter { at: npc.at, distance: npc.hunt_range, vis: hunt.vis, kind, category: if hunt.prey == Prey::Player { -1 } else { hunt.category }, attackable: false };
        let found: Vec<Target> = match hunt.prey {
            Prey::Player => {
                let players = self.search_all::<crate::player::Player>(filter);
                players.into_iter().filter(|&p| self.is_prey(id, p, hunt)).map(Target::Player).collect()
            }
            Prey::Npc => self.search_all(filter).into_iter().map(Target::Npc).collect(),
            Prey::Obj => self.search_all(filter).into_iter().map(Target::Obj).collect(),
            _ => self.search_all(filter).into_iter().map(Target::Loc).collect(),
        };
        self.npcs[id].hunt_target = fastrand::choice(found);
    }

    fn is_prey(&mut self, id: NpcId, player: crate::walker::PlayerId, hunt: &HuntType) -> bool {
        let (npc, p) = (&self.npcs[id], &self.players[player]);
        if hunt.not_busy && p.busy() || hunt.afk && p.is_afk() {
            return false;
        }
        if hunt.not_too_strong && !p.in_wilderness() && p.combat > npc.config(&self.types).vislevel * 2 {
            return false;
        }
        if npc.target != Some(Target::Player(player)) && !self.ground.is_multiway(p.at) {
            let recent = |tick: i32| tick.saturating_add(8) > self.tick;
            let own = |var: i32| npc.vars.get(var as usize).copied().unwrap_or(0);
            if hunt.not_combat != -1 && recent(p.var(hunt.not_combat)) || hunt.not_combat_self != -1 && recent(own(hunt.not_combat_self)) {
                return false;
            }
        }
        if hunt.vars.iter().any(|(var, test)| *var != -1 && !test.holds(p.var(*var))) {
            return false;
        }
        let Some((inv, what, test)) = hunt.inv else { return true };
        let types = self.types.clone();
        let count = self.inv(player, inv).map_or(0, |inv| match what {
            Carries::Obj(obj) => inv.total(obj),
            Carries::Param(param) => crate::commands::inv::total_param(&types, inv, param, false),
            Carries::Category(category) => crate::commands::inv::total_category(&types, inv, category),
        });
        test.holds(count)
    }

    /// Goes after whatever the hunt found.
    fn take_prey(&mut self, id: NpcId) {
        let types = self.types.clone();
        let npc = &self.npcs[id];
        let (Some(target), Some(hunt)) = (npc.hunt_target, types.hunts.get(npc.hunt_mode)) else { return };
        if hunt.prey == Prey::Off {
            return;
        }
        if (mode::QUEUE1..=mode::QUEUE20).contains(&hunt.new_mode) {
            let script = trigger_of(hunt.new_mode).and_then(|t| self.scripts.find(t, npc.kind, npc.config(&types).category)).cloned();
            if let Some(script) = script {
                let mut run = self.prepare(&script, Some(Target::Npc(id)), None, &[]);
                self.execute(&mut run);
            }
        } else {
            self.send_npc(id, target, hunt.new_mode);
        }
        let npc = &mut self.npcs[id];
        npc.hunt_target = None;
        npc.hunt_clock = 0;
        if !hunt.keep_hunting {
            npc.hunt_mode = -1;
        }
    }

    // Scripts that wait

    fn npc_timer(&mut self, id: NpcId) {
        let npc = &mut self.npcs[id];
        if npc.timer_interval <= 0 {
            return;
        }
        npc.timer_clock += 1;
        if npc.timer_clock < npc.timer_interval {
            return;
        }
        let script = self.scripts.find(trigger::AI_TIMER, npc.kind, npc.config(&self.types).category).cloned();
        if let Some(script) = script {
            let run = self.prepare(&script, Some(Target::Npc(id)), None, &[]);
            self.play_npc(id, run);
            self.npcs[id].timer_clock = 0;
        }
    }

    fn npc_queue(&mut self, id: NpcId) {
        if !self.npcs[id].active {
            return;
        }
        let mut at = self.npcs[id].queue.first();
        while let Some(request) = at {
            let npc = &mut self.npcs[id];
            let mut due = false;
            if !npc.delayed
                && let Some(q) = npc.queue.get(request)
            {
                q.delay -= 1;
                due = q.delay <= 0;
            }
            if due && let Some(q) = npc.queue.take(request) {
                let script = self.scripts.find(q.trigger, npc.kind, npc.config(&self.types).category).cloned();
                if let Some(script) = script {
                    let mut run = self.prepare(&script, Some(Target::Npc(id)), None, &[]);
                    run.context.last_int = q.arg;
                    self.play_npc(id, run);
                }
            }
            at = self.npcs[id].queue.following();
        }
    }

    // Moving and interacting

    /// Sends an npc after something. False if it is not there.
    pub fn send_npc(&mut self, id: NpcId, target: Target, op: i32) -> bool {
        if !self.is_valid(target, None) {
            return false;
        }
        let kind = self.kind_of(target);
        let area = self.spot(target).area;
        let npc = &mut self.npcs[id];
        npc.target = Some(target);
        npc.op = op;
        npc.ap_range = 10;
        npc.ap_range_called = false;
        npc.subject = (kind, -1);
        if !target.is_mobile() {
            npc.face_later = Some((fine(area.x, area.width), fine(area.z, area.length)));
        }
        true
    }

    fn npc_move(&mut self, id: NpcId) {
        let types = self.types.clone();
        let npc = &mut self.npcs[id];
        if !npc.is_valid() {
            return;
        }
        if npc.op == mode::NULL {
            npc.op = npc.config(&types).defaultmode;
        }
        match npc.op {
            mode::NONE => {
                self.step_npc(id);
                return;
            }
            mode::WANDER => return self.npc_wander(id),
            mode::PATROL => return self.npc_patrol(id),
            _ => {}
        }
        let op = npc.op;
        let Some(target) = npc.target.filter(|&t| self.is_npc_target_valid(id, t)) else {
            self.npcs[id].reset_defaults(&types);
            return;
        };
        match op {
            mode::ESCAPE => self.npc_escape(id, target),
            mode::FOLLOW => {
                self.npc_path_to(id, target);
                self.step_npc(id);
            }
            mode::FACE => {}
            mode::FACE_CLOSE => {
                if self.npcs[id].area().distance(&self.spot(target).area) > 1 {
                    self.npcs[id].reset_defaults(&types);
                }
            }
            _ => self.npc_act(id, target),
        }
    }

    /// Walks. Whether it is somewhere else than when the tick began.
    fn step_npc(&mut self, id: NpcId) -> bool {
        let types = self.types.clone();
        let npc = &mut self.npcs[id];
        if npc.config(&types).moverestrict == MoveRestrict::NoMove {
            return false;
        }
        if npc.speed != Speed::Instant {
            npc.speed = Speed::Walk;
        }
        if npc.has_path() {
            if npc.walktrigger != -1 {
                let queue = std::mem::replace(&mut npc.walktrigger, -1);
                let arg = Val::Int(npc.walktrigger_arg);
                let script = self.scripts.find(trigger::AI_QUEUE1 + queue, npc.kind, npc.config(&types).category).cloned();
                if let Some(script) = script {
                    let mut run = self.prepare(&script, Some(Target::Npc(id)), None, &[arg]);
                    self.execute(&mut run);
                }
            }
            let npc = &mut self.npcs[id];
            let legs = npc.legs(&types);
            npc.walk(&mut self.ground, legs);
        }
        let npc = &mut self.npcs[id];
        let moved = npc.last_at.is_none_or(|last| (last.x, last.z) != (npc.at.x, npc.at.z));
        if moved {
            npc.last_movement = self.tick + 1;
            npc.stuck = 0;
        }
        moved
    }

    fn is_npc_target_valid(&self, id: NpcId, target: Target) -> bool {
        let npc = &self.npcs[id];
        if self.spot(target).level != npc.at.level || !self.is_in_range(id) {
            return false;
        }
        match target {
            Target::Npc(other) => self.npcs[other].kind == npc.subject.0 && self.npcs[other].active,
            Target::Loc(loc) => self.ground.locs[loc].form.kind == npc.subject.0 && self.is_valid(target, None),
            _ => self.is_valid(target, None),
        }
    }

    /// Whether its target is not too far from where it belongs.
    pub fn is_in_range(&self, id: NpcId) -> bool {
        let npc = &self.npcs[id];
        let Some(target) = npc.target else { return true };
        let t = npc.config(&self.types);
        let (max, start, it) = (t.maxrange, npc.start, self.spot(target).area);
        let distance = coord::distance(it.x, it.z, start.x, start.z);
        match is_op(npc.op) {
            Some(true) => {
                let corner = (it.x - start.x).abs() == max + 1 && (it.z - start.z).abs() == max + 1;
                distance <= max + 1 && !corner
            }
            Some(false) => distance <= max + t.attackrange,
            None if npc.op == mode::ESCAPE => {
                let home = |a: Area| a.distance(&Area::new(start.x, start.z, a.width, a.length));
                home(it) <= max || home(npc.area()) <= max
            }
            None => distance <= max + 1,
        }
    }

    fn npc_wander(&mut self, id: NpcId) {
        let npc = &mut self.npcs[id];
        let t = npc.config(&self.types);
        if t.moverestrict != MoveRestrict::NoMove && fastrand::f64() < 0.125 {
            npc.wander(t.wanderrange);
        }
        self.step_npc(id);
        let npc = &mut self.npcs[id];
        npc.stuck += 1;
        if npc.stuck > 501 {
            let start = npc.start;
            if npc.at != start {
                npc.teleport(&mut self.ground, start, false);
            }
            npc.stuck = 0;
        }
    }

    fn npc_patrol(&mut self, id: NpcId) {
        let types = self.types.clone();
        let npc = &mut self.npcs[id];
        let patrol = &npc.config(&types).patrol;
        let Some(&(point, wait)) = patrol.get(npc.next_patrol).or(patrol.first()) else {
            self.step_npc(id);
            return;
        };
        let to = Coord::unpack(point);
        if !npc.has_path() && npc.target.is_none() {
            npc.walk_to(to.x, to.z);
        }
        npc.stuck += 1;
        if npc.stuck >= 32 || npc.at.level != to.level {
            npc.teleport(&mut self.ground, to, false);
            npc.stuck = 0;
        }
        if (npc.at.x, npc.at.z) == (to.x, to.z) {
            if npc.patrol_delay < 0 {
                npc.patrol_delay = wait;
            }
            npc.patrol_delay -= 1;
            if npc.patrol_delay < 0 {
                npc.next_patrol = (npc.next_patrol + 1) % patrol.len();
                npc.patrol_delay = -1;
                let next = Coord::unpack(patrol[npc.next_patrol].0);
                npc.walk_to(next.x, next.z);
            }
        }
        self.step_npc(id);
    }

    fn npc_escape(&mut self, id: NpcId, target: Target) {
        let types = self.types.clone();
        let it = self.spot(target).area;
        let npc = &mut self.npcs[id];
        let (x, z, level) = (npc.at.x, npc.at.z, npc.at.level);
        if coord::distance(x, z, it.x, it.z) > 25 {
            npc.reset_defaults(&types);
            return;
        }
        let dx = if it.x >= x { -1 } else { 1 };
        let dz = if it.z >= z { -1 } else { 1 };
        let max = npc.config(&types).maxrange;
        let (terrain, extra) = npc.legs(&types).unwrap_or((Terrain::Normal, crate::route::flag::NULL));
        let start = npc.start;
        let free = |dx: i32, dz: i32| {
            self.ground.collision.can_travel(level, x, z, dx, dz, npc.size, extra, terrain) && coord::distance(x + dx, z + dz, start.x, start.z) <= max
        };
        if let Some((dx, dz)) = [(dx, dz), (dx, 0), (0, dz)].into_iter().find(|&(dx, dz)| free(dx, dz)) {
            npc.walk_to(x + dx, z + dz);
        }
        let moved = self.step_npc(id);
        let npc = &mut self.npcs[id];
        if !moved {
            npc.stuck += 1;
        }
        let cornered = (npc.at.x - start.x).abs() >= max && (npc.at.z - start.z).abs() >= max;
        if npc.stuck >= 5 && !cornered {
            npc.reset_defaults(&types);
            npc.stuck = 0;
        }
    }

    fn npc_act(&mut self, id: NpcId, target: Target) {
        self.npcs[id].stuck = 0;
        if self.npc_try(id, target, true) {
            return;
        }
        self.npc_path_to(id, target);
        let moved = self.step_npc(id);
        let types = self.types.clone();
        let npc = &mut self.npcs[id];
        if moved && !npc.config(&types).givechase {
            npc.reset_defaults(&types);
            return;
        }
        if let Some(target) = npc.target {
            self.npc_try(id, target, false);
        }
    }

    fn npc_try(&mut self, id: NpcId, target: Target, scenery: bool) -> bool {
        let npc = &self.npcs[id];
        let near = match is_op(npc.op) {
            Some(true) => (target.is_mobile() || scenery) && self.can_reach(npc.spot(), target),
            Some(false) => self.can_approach(npc.spot(), target, npc.config(&self.types).attackrange, true),
            None => false,
        };
        if !near {
            return false;
        }
        let script = trigger_of(npc.op).and_then(|t| self.scripts.find(t, npc.kind, npc.config(&self.types).category)).cloned();
        if let Some(script) = script {
            let run = self.prepare(&script, Some(Target::Npc(id)), Some(target), &[]);
            self.play_npc(id, run);
        }
        true
    }

    fn npc_path_to(&mut self, id: NpcId, target: Target) {
        let to = self.spot(target).area;
        let types = self.types.clone();
        let npc = &mut self.npcs[id];
        if target.is_mobile() && npc.area().intersects(&to) {
            npc.random_walk();
            return;
        }
        if npc.legs(&types).is_none() {
            return;
        }
        if !target.is_mobile() || npc.pathing == Pathing::Fly {
            npc.walk_to(to.x, to.z);
            return;
        }
        match self.ground.collision.find_naive_path(npc.at.level, npc.area(), to, 0, Terrain::Normal) {
            Some((x, z)) if (x, z) == (npc.at.x, npc.at.z) => {}
            Some((x, z)) => npc.walk_to(x, z),
            None => npc.path.clear(),
        }
    }
}
