//! What a player does in a tick, besides what they ask for.

use crate::{
    coord::fine,
    player::Kind,
    route::{Approach, Area, Terrain, flag},
    script::Script,
    stats,
    trigger::*,
    types::Val,
    vm::Status,
    walker::{Pathing, PlayerId, Speed, Target, player_mask as mask},
    world::World,
};
use std::sync::Arc;

/// Following somebody is an interaction that never does anything.
fn is_follow(op: i32) -> bool {
    matches!(op, APPLAYER3 | OPPLAYER3)
}

impl World {
    pub(crate) fn player_turn(&mut self, id: PlayerId) {
        let tick = self.tick;
        let p = &mut self.players[id];
        if p.delayed && tick >= p.delayed_until {
            p.delayed = false;
        }
        if !p.delayed && p.script.as_ref().is_some_and(|s| s.status == Status::Suspended) {
            self.resume(id);
        }
        self.player_queues(id);
        if !self.players[id].logging_out {
            self.player_timers(id, false);
            self.player_timers(id, true);
        }
        self.engine_queue(id);
        self.face_target_player(id);
        self.interact(id);
        self.players[id].face_scenery();
        self.update_energy(id);
        let p = &mut self.players[id];
        if p.masks & mask::EXACT_MOVE == 0 {
            p.check_distance();
        }
    }

    fn face_target_player(&mut self, id: PlayerId) {
        let target = self.players[id].target;
        let face = self.face_of(target);
        let p = &mut self.players[id];
        p.set_face_entity(face);
        if let Some(target) = target.filter(|t| t.is_mobile()) {
            let area = self.spot(target).area;
            self.players[id].focus(fine(area.x, area.width), fine(area.z, area.length), false);
        }
    }

    // Scripts that wait

    fn player_queues(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        if p.queue.iter().any(|q| q.kind == Kind::Strong) {
            p.close_requested = true;
        }
        if std::mem::take(&mut p.close_requested) {
            self.close_modal(id, true);
        }
        for weak in [false, true] {
            // A script that is queued by the one before the last still runs in this tick, but not one that is
            // queued by the last. That is how the original has always worked.
            let mut at = self.waiting(id, weak).first();
            while let Some(request) = at {
                let leaving = self.players[id].logging_out;
                let mut due = false;
                if let Some(q) = self.waiting(id, weak).get(request) {
                    if leaving && q.kind == Kind::Long && q.args.first() == Some(&Val::Int(0)) {
                        q.delay = 0;
                    }
                    due = q.delay <= 0;
                    q.delay -= 1;
                }
                if due
                    && self.can_access(id)
                    && let Some(mut q) = self.waiting(id, weak).take(request)
                {
                    if q.kind == Kind::Long && !q.args.is_empty() {
                        q.args.remove(0);
                    }
                    self.play_new(id, &q.script, None, &q.args, true);
                }
                at = self.waiting(id, weak).following();
            }
        }
    }
    fn waiting(&mut self, id: PlayerId, weak: bool) -> &mut crate::queue::Queue<crate::player::Queued> {
        let p = &mut self.players[id];
        if weak { &mut p.weak_queue } else { &mut p.queue }
    }

    fn engine_queue(&mut self, id: PlayerId) {
        let mut at = self.players[id].engine_queue.first();
        while let Some(request) = at {
            let mut script = None;
            if let Some(q) = self.players[id].engine_queue.get(request) {
                script = (q.delay <= 0).then(|| q.script.clone());
                q.delay -= 1;
            }
            if let Some(script) = script
                && self.can_access(id)
            {
                self.play_new(id, &script, None, &[], true);
                self.players[id].engine_queue.take(request);
            }
            at = self.players[id].engine_queue.following();
        }
    }

    fn player_timers(&mut self, id: PlayerId, soft: bool) {
        let mut at = 0;
        while let Some(timer) = self.players[id].timers.get(at) {
            let script = timer.script.id;
            if timer.soft == soft && self.tick >= timer.clock.saturating_add(timer.interval) && (soft || self.can_access(id)) {
                let tick = self.tick;
                let timer = &mut self.players[id].timers[at];
                timer.clock = tick;
                let (what, args) = (timer.script.clone(), timer.args.clone());
                self.play_new(id, &what, None, &args, !soft);
            }
            at = self.players[id].timers.iter().position(|t| t.script.id == script).map_or(at, |at| at + 1);
        }
    }

    // Interactions

    /// Sends a player after something. False if it is not there.
    pub fn send_player(&mut self, id: PlayerId, target: Target, op: i32, com: i32) -> bool {
        if !self.is_valid(target, Some(self.players[id].hash)) {
            return false;
        }
        let kind = self.kind_of(target);
        let area = self.spot(target).area;
        let p = &mut self.players[id];
        p.target = Some(target);
        p.op = op;
        p.ap_range = 10;
        p.ap_range_called = false;
        p.subject = (kind, if com == 0 { -1 } else { com });
        if !target.is_mobile() {
            p.face_later = Some((fine(area.x, area.width), fine(area.z, area.length)));
        }
        true
    }
    /// Forgets what the player was after, but not where they walk.
    pub fn clear_action(&mut self, id: PlayerId) {
        self.players[id].forget_target();
        self.close_modal(id, true);
    }
    pub fn stop_action(&mut self, id: PlayerId) {
        self.clear_action(id);
        self.players[id].unset_map_flag();
    }

    fn trigger_on(&self, id: PlayerId, target: Target, step: i32) -> Option<Arc<Script>> {
        let p = &self.players[id];
        let kind = if p.subject.1 != -1 { p.subject.1 } else { self.kind_of(target) };
        self.scripts.find(p.op + step, kind, self.category_of(target)).cloned()
    }

    /// Whether somebody can use a target from where they stand.
    pub(crate) fn can_reach(&self, from: crate::walker::Spot, target: Target) -> bool {
        let to = self.spot(target);
        if to.level != from.level {
            return false;
        }
        let reached = |how: Approach| self.ground.collision.reached(from.level, from.area.x, from.area.z, from.area.width, to.area, how);
        match target {
            Target::Loc(loc) => reached(self.approach(loc)),
            Target::Obj(_) => reached(Approach::ENTITY) || reached(Approach::TILE),
            _ => reached(Approach::ENTITY),
        }
    }
    fn approach(&self, loc: crate::ground::LocId) -> Approach {
        let form = self.ground.locs[loc].form;
        Approach { shape: form.shape, angle: form.angle, closed_sides: self.types.locs.at(form.kind).forceapproach }
    }

    /// Whether a target is near enough and in sight. Npcs have it checked from the target's side.
    pub(crate) fn can_approach(&self, from: crate::walker::Spot, target: Target, range: i32, backwards: bool) -> bool {
        let to = self.spot(target);
        if to.level != from.level || target.is_mobile() && from.area.intersects(&to.area) || from.area.distance(&to.area) > range {
            return false;
        }
        let (a, b) = if backwards { (to.area, from.area) } else { (from.area, to.area) };
        self.ground.collision.line_of_sight(from.level, a, b, flag::BLOCK_NPC_AND_PLAYERS)
    }

    fn try_interact(&mut self, id: PlayerId, scenery: bool) -> bool {
        let p = &self.players[id];
        let Some(target) = p.target.filter(|_| !is_follow(p.op)) else { return false };
        if !self.can_access(id) {
            return false;
        }
        let op = self.trigger_on(id, target, TO_OP);
        let ap = self.trigger_on(id, target, 0);
        let p = &self.players[id];
        if matches!(p.op, APPLAYERU | APNPCU | APLOCU | APOBJU) {
            let (slot, item) = (p.last_use_slot, p.last_use_item);
            if !self.inv(id, self.types.inv).is_some_and(|inv| inv.has_at(slot, item)) {
                self.players[id].forget_target();
                return false;
            }
        }
        let p = &self.players[id];
        let (spot, range) = (p.spot(), p.ap_range);
        let may_op = target.is_mobile() || scenery;
        if let Some(op) = op
            && may_op
            && self.can_reach(spot, target)
        {
            let p = &mut self.players[id];
            p.target = None;
            p.path.clear();
            self.play_new(id, &op, Some(target), &[], true);
            let p = &mut self.players[id];
            p.next_target = p.target.replace(target);
            return true;
        }
        let near = self.can_approach(spot, target, range, false);
        if let Some(ap) = ap.filter(|_| near) {
            let p = &mut self.players[id];
            p.ap_range_called = false;
            p.target = None;
            let path = std::mem::take(&mut p.path);
            self.play_new(id, &ap, Some(target), &[], true);
            let p = &mut self.players[id];
            p.next_target = p.target.replace(target);
            if p.next_target.is_some() {
                p.path.clear();
            } else if p.ap_range_called {
                p.path = path;
                return false;
            }
            return true;
        }
        if near {
            self.players[id].ap_range = -1;
            return false;
        }
        if may_op && self.can_reach(spot, target) {
            self.no_script(id, target);
            return true;
        }
        false
    }

    fn no_script(&mut self, id: PlayerId, target: Target) {
        if !self.config.production && self.trigger_on(id, target, TO_OP).is_none() && self.trigger_on(id, target, 0).is_none() {
            let p = &self.players[id];
            let types = &self.types;
            let what = match target {
                Target::Npc(npc) => types.npcs.name(self.npcs[npc].kind),
                Target::Loc(loc) => types.locs.name(self.ground.locs[loc].form.kind),
                Target::Obj(obj) => types.objs.name(self.ground.objs[obj].kind),
                Target::Player(_) if p.op == APPLAYERT => types.component_name(p.subject.1),
                Target::Player(_) if p.op == APPLAYERU => types.objs.name(p.last_use_item),
                Target::Player(_) => "_",
            };
            let text = format!("No trigger for [{},{what}]", crate::trigger::name(p.op + TO_OP));
            self.players[id].message(&text);
        }
        let p = &mut self.players[id];
        p.message("Nothing interesting happens.");
        p.path.clear();
    }

    fn is_target_valid(&self, id: PlayerId, target: Target) -> bool {
        let p = &self.players[id];
        self.spot(target).level == p.at.level && (!matches!(target, Target::Npc(_) | Target::Loc(_)) || self.kind_of(target) == p.subject.0) && self.is_valid(target, Some(p.hash))
    }

    /// A script that runs when the player walks, such as the one that frees them from a spell.
    pub(crate) fn walktrigger(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        if p.walktrigger == -1 || p.protect || p.delayed {
            return;
        }
        let script = std::mem::replace(&mut p.walktrigger, -1);
        if let Some(script) = self.scripts.get(script).cloned() {
            let mut run = self.prepare(&script, Some(Target::Player(id)), None, &[]);
            self.run_for(id, &mut run, true, false);
        }
    }

    fn interact(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        p.follow = p.last_step;
        p.next_target = None;
        let follow = is_follow(p.op);
        let mut interacted = false;
        if let Some(target) = p.target
            && self.can_access(id)
        {
            if !self.is_target_valid(id, target) {
                let p = &mut self.players[id];
                p.forget_target();
                p.unset_map_flag();
                return;
            }
            if self.config.client_routes && !follow {
                self.walktrigger(id);
            }
            interacted = self.try_interact(id, false);
        }
        if !interacted {
            self.path_to_target(id);
            if self.players[id].has_path() && self.can_access(id) {
                self.walktrigger(id);
            }
            if !self.players[id].has_path() && follow {
                self.players[id].forget_target();
            }
            self.move_player(id);
            if self.players[id].target.is_some() && self.can_access(id) && !follow {
                let still = self.players[id].steps == 0;
                interacted = self.try_interact(id, still);
                let p = &mut self.players[id];
                if !interacted && !p.ap_range_called && !p.has_path() && p.steps == 0 {
                    p.message("I can't reach that!");
                    p.forget_target();
                }
            }
        }
        let p = &mut self.players[id];
        if p.next_target.is_some() {
            p.target = p.next_target;
        } else if interacted && !p.ap_range_called {
            p.forget_target();
        }
        if !p.has_path() && p.steps > 0 {
            p.unset_map_flag();
        }
    }

    /// Walks after somebody who may have moved on.
    fn path_to_target(&mut self, id: PlayerId) {
        let p = &self.players[id];
        let Some(target) = p.target.filter(|t| t.is_mobile()) else { return };
        if p.on_last_leg() && is_follow(p.op) {
            let (x, z) = match target {
                Target::Player(other) => self.players[other].follow,
                Target::Npc(other) => self.npcs[other].follow,
                _ => return,
            };
            self.players[id].walk_to(x, z);
            return;
        }
        if !self.can_access(id) {
            return;
        }
        let to = self.spot(target).area;
        let p = &self.players[id];
        let from = p.area();
        if p.pathing != Pathing::Naive {
            if p.on_last_leg() {
                self.find_way(id, target);
            }
            return;
        }
        if from.intersects(&to) {
            self.players[id].random_walk();
        } else if p.on_last_leg() {
            let far = |&(x, z): &(i32, i32)| (to.x - x).abs() > 1 || (to.z - z).abs() > 1;
            if p.path.first().is_none_or(far) {
                let way = self.ground.collision.find_naive_path(p.at.level, from, to, 0, Terrain::Normal);
                self.players[id].path = way.into_iter().collect();
            }
        }
    }

    /// Finds the way to a target around everything in between.
    pub fn find_way(&mut self, id: PlayerId, target: Target) {
        let p = &self.players[id];
        if p.pathing != Pathing::Smart {
            // Clients have already sent the way.
            let to = self.spot(target).area;
            if !target.is_mobile() || p.pathing == Pathing::Fly {
                self.players[id].walk_to(to.x, to.z);
            } else if let Some((x, z)) = self.ground.collision.find_naive_path(p.at.level, p.area(), to, 0, Terrain::Normal) {
                if (x, z) != (p.at.x, p.at.z) {
                    self.players[id].walk_to(x, z);
                }
            } else {
                self.players[id].path.clear();
            }
            return;
        }
        let (at, size, to) = (p.at, p.size, self.spot(target).area);
        let how = match target {
            Target::Loc(loc) => self.approach(loc),
            Target::Obj(_) => Approach::TILE,
            _ => Approach::ENTITY,
        };
        if matches!(target, Target::Obj(_)) && (at.x, at.z) == (to.x, to.z) {
            self.players[id].walk_to(at.x, at.z);
            return;
        }
        let path = self.ground.collision.find_path(at.level, at.x, at.z, size, to, how);
        self.players[id].follow_path(path);
    }
    pub fn find_way_to(&mut self, id: PlayerId, x: i32, z: i32) {
        let (at, size) = (self.players[id].at, self.players[id].size);
        let path = self.ground.collision.find_path(at.level, at.x, at.z, size, Area::tile(x, z), Approach::TILE);
        self.players[id].follow_path(path);
    }

    fn move_player(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        // Nobody walks with an interface open and something waiting.
        if p.move_click && p.busy() && !(p.queue.is_empty() && p.engine_queue.is_empty()) {
            return;
        }
        if p.speed != Speed::Instant {
            p.speed = if p.stance[6] == -1 {
                Speed::Walk
            } else if p.run || p.temp_run {
                Speed::Run
            } else {
                Speed::Walk
            };
        }
        if !p.walk(&mut self.ground, Some((Terrain::Normal, flag::BLOCK_NPC_AND_PLAYERS))) {
            p.temp_run = false;
        }
        if p.steps > 0 {
            p.last_movement = self.tick + 1;
        }
    }

    fn update_energy(&mut self, id: PlayerId) {
        let p = &mut self.players[id];
        if p.delayed {
            return;
        }
        if p.steps < 2 {
            p.data.energy = (p.data.energy + p.data.base[stats::AGILITY] as i32 / 6 + 8).min(10000);
        } else {
            let kg = (f64::from(p.weight) / 1000.0).clamp(0.0, 64.0);
            p.data.energy = (p.data.energy - (67.0 + 67.0 * kg / 64.0) as i32).max(0);
        }
        if p.data.energy == 0 {
            p.set_run(&self.types, 0);
        }
        if p.data.energy < 100 {
            p.temp_run = false;
        }
    }
}
