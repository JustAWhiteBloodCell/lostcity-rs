//! Commands about players.

use super::{check, coord, share, vis, within};
use crate::{
    op::*,
    orders::{Goods, Wealth},
    player::{Camera, Kind, Queued, Timer},
    script::Script,
    socket::to_client as out,
    stats::HITPOINTS,
    trigger::{
        APLOC1, APLOCU, APNPC1, APNPCT, APNPCU, APOBJ1, APOBJU, APPLAYER1, APPLAYER3, APPLAYERT, APPLAYERU, INV_BUTTON1, INV_BUTTON5, INV_BUTTOND, OPHELD1, OPHELDT,
        OPHELDU, OPPLAYER3, TO_OP,
    },
    types::{Table, Val},
    vm::{Outcome, Status, not_null, valid},
    walker::{ExactMove, PlayerId, Speed, Target, player_mask as mask},
    world::{Filter, Run, World, pointer},
};
use std::sync::Arc;

/// Which female part looks like which male one.
pub fn to_female(part: i32) -> i32 {
    match part {
        0 => 45,
        1..=9 => part + 46,
        18..=25 => 56,
        26..=44 => [61, 63, 62, 65, 64, 63, 66, 67, 68, 69, 70, 71, 72, 76, 75, 78, 79, 80, 81][part as usize - 26],
        _ => -1,
    }
}
pub fn to_male(part: i32) -> i32 {
    match part {
        45 => 0,
        46..=55 => part - 46,
        56..=60 => 18,
        61..=64 => part - 35,
        65 => 29,
        66..=72 => part - 34,
        73 | 74 | 77 => 36,
        75 => 40,
        76 => 39,
        78..=81 => part - 37,
        _ => -1,
    }
}

/// Carries colours over to the next lines of a text, which the client would forget.
fn carry_colours(text: &str) -> String {
    if !text.contains("\\n") || !text.contains('@') {
        return text.into();
    }
    let has = |line: &[char], at: usize, what: &str| line.get(at..at + 5).is_some_and(|l| l.iter().copied().eq(what.chars()));
    let mut colour: Option<Vec<char>> = None;
    let mut lines = Vec::new();
    for (i, line) in text.split("\\n").enumerate() {
        let mut line: Vec<char> = line.chars().collect();
        if i > 0 && !line.is_empty() && let Some(before) = &colour {
            if let Some(at) = (0..line.len()).find(|&at| has(&line, at, "@str@")) {
                if !has(&line, at + 5, "@bla@") {
                    line.splice(at + 5..at + 5, "@bla@".chars());
                }
                colour = None;
            } else {
                line.splice(0..0, before.iter().copied());
            }
        }
        let mut at = 0;
        while at + 4 < line.len() {
            if line[at] == '@' && line[at + 4] == '@' {
                if has(&line, at, "@str@") {
                    colour = None;
                    if has(&line, at + 5, "@bla@") {
                        at += 10;
                        continue;
                    }
                } else {
                    colour = Some(line[at..at + 5].to_vec());
                }
                at += 5;
            } else {
                at += 1;
            }
        }
        lines.push(line.into_iter().collect::<String>());
    }
    lines.join("\\n")
}

fn stat(v: i32) -> Outcome<usize> {
    within(v, 0, 20, "PlayerStat").map(|v| v as usize)
}
/// One of the five options of something, from 0.
fn option(v: i32, what: &str) -> Outcome<usize> {
    let op = not_null(v)?;
    if (1..=5).contains(&op) { Ok(op as usize - 1) } else { Err(format!("Invalid {what}: {op}")) }
}
fn script(world: &World, id: i32, what: &str) -> Outcome<Arc<Script>> {
    world.scripts.get(id).cloned().ok_or_else(|| format!("Unable to find {what} script: {id}"))
}
fn has<T>(table: &Table<T>, id: i32, ops: impl Fn(&T) -> &crate::types::Ops, op: usize) -> bool {
    table.get(id).is_some_and(|t| ops(t)[op].as_deref().is_some_and(|o| !o.is_empty()))
}

impl World {
    /// Puts a player somewhere else. Only staff can go where there is nothing.
    pub fn teleport_player(&mut self, id: PlayerId, to: crate::coord::Coord, jump: bool) {
        let p = &mut self.players[id];
        let anywhere = p.staff >= 3;
        if !p.teleport(&mut self.ground, to, anywhere) {
            p.message("Invalid teleport!");
        }
        if jump {
            p.speed = Speed::Instant;
            p.jump = true;
        }
    }

    pub(super) fn player_command(&mut self, op: u16, s: &mut Run) -> Outcome {
        let types = self.types.clone();
        match op {
            FINDUID => {
                let uid = s.int();
                s.find(self.player_by_uid(uid).map(Target::Player));
                return Ok(());
            }
            P_FINDUID => {
                let uid = s.int();
                let nth = s.second() as usize;
                let own = s.context.players[nth].is_some_and(|p| self.players[p].uid == uid);
                let found = self.player_by_uid(uid).filter(|&p| self.can_access(p));
                if s.protected() && own {
                    s.push(1);
                } else {
                    if found.is_some() {
                        s.context.pointers |= pointer::PROTECTED << nth;
                    }
                    s.find(found.map(Target::Player));
                }
                return Ok(());
            }
            BOTH_HEROPOINTS => {
                let points = not_null(s.int())?;
                let nth = s.second() as usize;
                let (Some(from), Some(to)) = (s.context.players[nth], s.context.players[1 - nth]) else { return Err("player is null".into()) };
                let hash = self.players[from].hash;
                self.players[to].heroes.add(hash, points);
                return Ok(());
            }
            DAMAGE => {
                let [uid, kind, amount] = s.many();
                not_null(amount)?; within(kind, 0, 2, "Hit")?; not_null(uid)?;
                if let Some(p) = self.player_by_uid(uid) {
                    self.players[p].hit(amount, kind);
                }
                return Ok(());
            }
            HUNTALL => {
                let [at, distance, sight] = s.many();
                s.context.player_search = Some(self.search(Filter::new(coord(at)?, not_null(distance)?, vis(sight)?)));
                return Ok(());
            }
            HUNTNEXT => {
                let next = s.context.player_search.as_mut().map(|i| self.search_next(i)).transpose();
                let next = next.map_err(|e| format!("[HuntIterator] {e}"))?.flatten();
                s.find(next.map(Target::Player));
                return Ok(());
            }
            LAST_INT => {
                s.push(s.context.last_int);
                return Ok(());
            }
            _ => {}
        }
        let id = self.player(s)?;
        let p = &mut self.players[id];
        let tick = self.tick;
        // Packets that say something about a component.
        let mut tell = |s: &mut Run, packet, count: usize| -> Outcome {
            let mut values: Vec<i32> = (0..count).map(|_| s.int()).collect();
            values.reverse();
            not_null(values[0])?;
            p.send_shorts(packet, &values);
            Ok(())
        };
        match op {
            IF_SETANIM => return tell(s, out::IF_SETANIM, 2),
            IF_SETPOSITION => return tell(s, out::IF_SETPOSITION, 3),
            IF_SETSCROLLPOS => return tell(s, out::IF_SETSCROLLPOS, 2),
            IF_SETPLAYERHEAD => return tell(s, out::IF_SETPLAYERHEAD, 1),
            _ => {}
        }
        match op {
            // Looking and moving
            ANIM => {
                let [seq, delay] = s.many();
                p.animate(&types, seq, delay);
            }
            BUILDAPPEARANCE => p.rebuild_appearance(check(&types.invs, s.int(), "Inv")?),
            COORD => s.push(p.at.pack()),
            FACESQUARE => {
                let at = coord(s.int())?;
                p.face_tile(at.x, at.z);
            }
            READYANIM | TURNANIM | WALKANIM | WALKANIM_B | WALKANIM_L | WALKANIM_R | RUNANIM => {
                let seq = s.int();
                let at = [READYANIM, TURNANIM, WALKANIM, WALKANIM_B, WALKANIM_L, WALKANIM_R, RUNANIM].iter().position(|&o| o == op).unwrap();
                p.stance[at] = if seq == -1 && op == RUNANIM { -1 } else { check(&types.seqs, seq, "Seq")? };
            }
            SAY => p.speak(s.str()),
            SPOTANIM_PL => {
                let [spotanim, height, delay] = s.many();
                p.play_spotanim(spotanim, height, not_null(delay)?);
            }
            P_ANIMPROTECT => p.anim_protect = not_null(s.int())? != 0,
            P_TRANSMOGRIFY => {
                let npc = s.int();
                if !(-1..types.npcs.len()).contains(&npc) {
                    return Err("Invalid npc.".into());
                }
                p.npc_look = npc;
            }
            GENDER => s.push(p.data.gender),
            TEXT_GENDER => {
                let female = s.str();
                let male = s.str();
                s.push_str(if p.data.gender == 0 { male } else { female });
            }
            SETGENDER => {
                let gender = within(s.int(), 0, 1, "Gender")?;
                for (i, part) in p.data.body.iter_mut().enumerate() {
                    *part = match gender {
                        1 => to_female(*part),
                        _ if i == 1 => 14,
                        _ => to_male(*part),
                    };
                }
                p.data.gender = gender;
            }
            SETIDKIT => {
                let [kit, colour] = s.many();
                let part = valid(&types.idks, kit, "Idk")?.part - if p.data.gender == 1 { 7 } else { 0 };
                if let Some(at) = usize::try_from(part).ok().and_then(|i| p.data.body.get_mut(i)) {
                    *at = kit;
                }
                let slot = match part {
                    0 | 1 => 0,
                    2 | 3 => 1,
                    5 => 2,
                    6 => 3,
                    _ => return Ok(()),
                };
                p.data.colours[slot] = colour;
            }
            SETIDKCOLOUR => {
                let [slot, colour] = s.many();
                let at = usize::try_from(slot).ok().and_then(|i| p.data.colours.get_mut(i));
                *at.ok_or_else(|| format!("Invalid idk slot: {slot}"))? = colour;
            }
            HEADICONS_GET => s.push(p.headicons),
            HEADICONS_SET => p.headicons = not_null(s.int())?,
            SET_SKILL_LEVEL => p.skill = not_null(s.int())?,
            ALLOWDESIGN => p.allow_design = not_null(s.int())? == 1,
            P_TELEPORT | P_TELEJUMP => {
                let to = coord(s.int())?;
                self.teleport_player(id, to, op == P_TELEJUMP);
            }
            P_EXACTMOVE => {
                let [from, to, start, end, facing] = s.many();
                let (from, to) = (coord(from)?, coord(to)?);
                p.unset_map_flag();
                let level = p.at.level;
                self.teleport_player(id, crate::coord::Coord { level, ..to }, false);
                let p = &mut self.players[id];
                p.exact_move = Some(ExactMove { from: (from.x, from.z), to: (to.x, to.z), start, end, facing });
                p.masks |= mask::EXACT_MOVE;
            }
            P_WALK => {
                let to = coord(s.int())?;
                self.find_way_to(id, to.x, to.z);
            }
            P_RUN => {
                let run = s.int();
                p.set_run(&types, run);
            }
            P_TEMPRUN => p.temp_run = true,
            HEALENERGY => p.data.energy = p.data.energy.saturating_add(not_null(s.int())?).clamp(0, 10000),
            RUNENERGY => s.push(p.data.energy),
            WEIGHT => s.push(p.weight),
            WALKTRIGGER => p.walktrigger = s.int(),
            GETWALKTRIGGER => s.push(p.walktrigger),

            // Waiting and doing
            BUSY => s.push_bool(p.busy() || p.logging_out),
            BUSY2 => s.push_bool(p.target.is_some() && !matches!(p.op, APPLAYER3 | OPPLAYER3) || p.has_path()),
            P_APRANGE => {
                p.ap_range = not_null(s.int())?;
                p.ap_range_called = true;
            }
            P_ARRIVEDELAY => {
                if p.last_movement >= tick {
                    p.delayed = true;
                    p.delayed_until = tick + 1;
                    s.status = Status::Suspended;
                }
            }
            P_DELAY => {
                p.delayed_until = tick + 1 + not_null(s.int())?;
                p.delayed = true;
                s.status = Status::Suspended;
            }
            P_COUNTDIALOG => {
                p.send(out::P_COUNTDIALOG, |_| {});
                s.status = Status::CountDialog;
            }
            P_PAUSEBUTTON => s.status = Status::PauseButton,
            P_STOPACTION => self.stop_action(id),
            P_CLEARPENDINGACTION => self.clear_action(id),
            P_LOGOUT => p.request_logout = true,
            P_PREVENTLOGOUT => {
                p.prevent_logout = Some(s.str());
                p.prevent_logout_until = tick + not_null(s.int())?;
            }
            P_OPHELD => return Err("unimplemented".into()),
            P_OPLOC => {
                let op = option(s.int(), "oploc")?;
                let loc = self.loc(s)?;
                if has(&types.locs, self.ground.locs[loc].form.kind, |t| &t.ops, op) {
                    self.stop_action(id);
                    let at = self.ground.locs[loc].at;
                    if !self.can_reach(self.players[id].spot(), Target::Loc(loc)) {
                        self.players[id].walk_to(at.x, at.z);
                    }
                    self.send_player(id, Target::Loc(loc), APLOC1 + op as i32, -1);
                }
            }
            P_OPNPC => {
                let op = option(s.int(), "opnpc")?;
                let npc = self.npc(s)?;
                if has(&types.npcs, self.npcs[npc].kind, |t| &t.ops, op) {
                    self.stop_action(id);
                    self.send_player(id, Target::Npc(npc), APNPC1 + op as i32, -1);
                }
            }
            P_OPNPCT => {
                let spell = not_null(s.int())?;
                let npc = self.npc(s)?;
                self.stop_action(id);
                self.send_player(id, Target::Npc(npc), APNPCT, spell);
            }
            P_OPOBJ => {
                let op = option(s.int(), "opobj")?;
                let obj = self.obj(s)?;
                if has(&types.objs, self.ground.objs[obj].kind, |t| &t.ops, op) {
                    self.stop_action(id);
                    let at = self.ground.objs[obj].at;
                    self.players[id].walk_to(at.x, at.z);
                    self.send_player(id, Target::Obj(obj), APOBJ1 + op as i32, -1);
                }
            }
            P_OPPLAYER | P_OPPLAYERT => {
                let v = s.int();
                let (trigger, com) = if op == P_OPPLAYER { (APPLAYER1 + option(v, "opplayer")? as i32, -1) } else { (APPLAYERT, not_null(v)?) };
                if let Some(other) = s.context.players[1] {
                    self.stop_action(id);
                    self.send_player(id, Target::Player(other), trigger, com);
                }
            }
            P_LOCMERGE => {
                let [start, end, south_east, north_west] = s.many();
                let (south_east, north_west) = (coord(south_east)?, coord(north_west)?);
                let slot = p.slot();
                self.ground.merge_loc(self.loc(s)?, slot, start, end, south_east, north_west);
            }

            // Queues and timers
            QUEUE | STRONGQUEUE | WEAKQUEUE | LONGQUEUE | QUEUEVARARG | STRONGQUEUEVARARG | WEAKQUEUEVARARG | LONGQUEUEVARARG => {
                let args = match op {
                    QUEUEVARARG | STRONGQUEUEVARARG | WEAKQUEUEVARARG | LONGQUEUEVARARG => {
                        let kinds = s.str();
                        Some(s.args(&kinds))
                    }
                    _ => None,
                };
                let mut last = if matches!(op, LONGQUEUE | LONGQUEUEVARARG) { vec![Val::Int(s.int())] } else { Vec::new() };
                last.extend(args.unwrap_or_else(|| vec![Val::Int(s.int())]));
                let [queued, delay] = s.many();
                let script = script(self, queued, "queue")?;
                let kind = match op {
                    QUEUE | QUEUEVARARG => Kind::Normal,
                    STRONGQUEUE | STRONGQUEUEVARARG => Kind::Strong,
                    WEAKQUEUE | WEAKQUEUEVARARG => Kind::Weak,
                    _ => Kind::Long,
                };
                let p = &mut self.players[id];
                let queue = if matches!(op, WEAKQUEUE | WEAKQUEUEVARARG) { &mut p.weak_queue } else { &mut p.queue };
                queue.push(Queued { kind, script, args: last, delay });
            }
            CLEARQUEUE => {
                let script = s.int();
                p.queue.retain(|q| q.script.id != script);
                p.weak_queue.retain(|q| q.script.id != script);
            }
            GETQUEUE => {
                let script = s.int();
                s.push(p.queue.iter().chain(p.weak_queue.iter()).filter(|q| q.script.id == script).count() as i32);
            }
            SETTIMER | SOFTTIMER => {
                let kinds = s.str();
                let args = s.args(&kinds);
                let [timer, interval] = s.many();
                let script = script(self, timer, "timer")?;
                let new = Timer { soft: op == SOFTTIMER, script, args, interval, clock: tick };
                let timers = &mut self.players[id].timers;
                match timers.iter_mut().find(|t| t.script.id == timer) {
                    Some(old) => *old = new,
                    None => timers.push(new),
                }
            }
            CLEARTIMER | CLEARSOFTTIMER => {
                let timer = s.int();
                p.timers.retain(|t| t.script.id != timer);
            }
            GETTIMER => {
                let timer = s.int();
                s.push(p.timers.iter().find(|t| t.script.id == timer).map_or(-1, |t| t.clock));
                script(self, timer, "timer")?;
            }

            // Levels
            STAT => {
                let stat = stat(s.int())?;
                s.push(p.data.levels[stat].into());
            }
            STAT_BASE => {
                let stat = stat(s.int())?;
                s.push(p.data.base[stat].into());
            }
            STAT_TOTAL => s.push(p.data.base.iter().map(|&l| i32::from(l)).sum()),
            STAT_ADD | STAT_SUB | STAT_BOOST | STAT_DRAIN | STAT_HEAL => {
                let [which, constant, percent] = s.many();
                let which = stat(which)?;
                not_null(constant)?; not_null(percent)?;
                let (base, now) = (i32::from(p.data.base[which]), i32::from(p.data.levels[which]));
                let by = share(constant, percent, if op == STAT_DRAIN { now } else { base });
                let (then, level) = match op {
                    STAT_ADD => (now.saturating_add(by), now.saturating_add(by).min(255)),
                    STAT_BOOST => {
                        let boosted = now.saturating_add(by).min(base.saturating_add(by)).max(now);
                        (boosted, boosted.min(255))
                    }
                    STAT_HEAL => (now.saturating_add(by), now.saturating_add(by).min(base).max(now)),
                    _ => (now.saturating_sub(by), now.saturating_sub(by).max(0)),
                };
                p.data.levels[which] = level.clamp(0, 255) as u8;
                if which == HITPOINTS && matches!(op, STAT_ADD | STAT_BOOST | STAT_HEAL) && level >= base {
                    p.heroes.clear();
                }
                if then != now {
                    self.change_stat(id, which as i32);
                }
            }
            STAT_ADVANCE => {
                let [which, xp] = s.many();
                not_null(which)?; not_null(xp)?;
                self.add_xp(id, stat(which)?, xp, true);
            }
            STAT_RANDOM => {
                let [which, low, high] = s.many();
                let level = i32::from(p.data.levels[stat(which)?]).min(99);
                let part = |of: i32, times: i32| (f64::from(of) * f64::from(times) / 98.0).floor();
                let value = part(low, 99 - level) + part(high, level - 1) + 1.0;
                s.push_bool(value > (fastrand::f64() * 256.0).floor());
            }
            FINDHERO => {
                let hero = p.heroes.first().and_then(|h| self.player_by_hash(h));
                if let Some(hero) = hero {
                    s.context.set(Target::Player(hero), 1);
                }
                s.push_bool(hero.is_some());
            }

            // Who they are and what they did
            UID => s.push(p.uid),
            NAME => s.push_str(p.name.as_str()),
            DISPLAYNAME => s.push_str(p.display.as_str()),
            STAFFMODLEVEL => s.push(p.staff),
            PLAYERMEMBER => s.push_bool(p.members),
            LOWMEM => s.push_bool(p.low_memory),
            AFK_EVENT => {
                let ready = std::mem::take(&mut p.afk_event);
                s.push_bool(ready && (self.config.debug || p.staff < 2));
            }
            LAST_COM => s.push(p.last_com),
            LAST_ITEM | LAST_SLOT | LAST_USEITEM | LAST_USESLOT | LAST_TARGETSLOT => {
                let trigger = s.context.trigger;
                let held = matches!(trigger, OPHELD1..=OPHELDT | INV_BUTTON1..=INV_BUTTON5);
                let used = [OPHELDU, APOBJU, APLOCU, APNPCU, APPLAYERU, APOBJU + TO_OP, APLOCU + TO_OP, APNPCU + TO_OP, APPLAYERU + TO_OP];
                let (allowed, value) = match op {
                    LAST_ITEM => (held, p.last_item),
                    LAST_SLOT => (held || trigger == INV_BUTTOND, p.last_slot),
                    LAST_USEITEM => (used.contains(&trigger), p.last_use_item),
                    LAST_USESLOT => (used.contains(&trigger), p.last_use_slot),
                    _ => (trigger == INV_BUTTOND, p.last_target_slot),
                };
                if !allowed {
                    return Err("is not safe to use in this trigger".into());
                }
                s.push(value);
            }
            LAST_LOGIN_INFO => {
                let now = crate::now();
                let last = if p.data.last_login == 0 { now } else { p.data.last_login };
                let (days, messages) = (((now - last) / 86_400_000) as i32, p.messages);
                let warn = !self.config.members && p.members;
                p.send(out::LAST_LOGIN_INFO, |w| {
                    w.p4(0x7f00_0001);
                    w.p2(days);
                    // Hides when the recovery questions were changed.
                    w.p1(201);
                    w.p2(messages);
                    w.p1(warn.into());
                });
                p.data.last_login = now;
            }
            SESSION_LOG => {
                let kind = s.int().wrapping_add(2);
                let text = s.str();
                self.log(id, kind, text);
            }
            WEALTH_EVENT => {
                let name = s.str();
                let [kind, count, value] = s.many();
                let items = vec![Goods { id: types.objs.id(&name), name, count }];
                self.log_wealth(id, Wealth { kind, items, value: value.into(), ..Default::default() });
            }

            // What the client shows and plays
            MES => {
                let text = s.str();
                p.message(&text);
            }
            CAM_LOOKAT | CAM_MOVETO => {
                let [at, height, speed, multiplier] = s.many();
                p.cameras.push(Camera { moves: op == CAM_MOVETO, at: coord(at)?, height, speed, multiplier });
            }
            CAM_SHAKE => {
                let values: [i32; 4] = s.many();
                p.send(out::CAM_SHAKE, |w| values.iter().for_each(|&v| w.p1(v)));
            }
            CAM_RESET => p.send(out::CAM_RESET, |_| {}),
            HINT_COORD => {
                let [offset, at, height] = s.many();
                let at = coord(at)?;
                p.hint(2 + offset, at.x, at.z, height);
            }
            HINT_NPC => {
                let npc = self.npc(s)?;
                let nid = self.npcs[npc].nid();
                self.players[id].hint(1, nid, 0, 0);
            }
            HINT_PL => {
                let other = self.nth_player(s, 1)?;
                let slot = self.players[other].slot();
                self.players[id].hint(10, slot, 0, 0);
            }
            HINT_STOP => p.hint(-1, 0, 0, 0),
            IF_CLOSE => self.close_modal(id, true),
            TUT_CLOSE => self.close_tutorial(id),
            IF_OPENCHAT => p.open_chat(not_null(s.int())?),
            IF_OPENMAIN => p.open_main(not_null(s.int())?),
            IF_OPENSIDE => p.open_side(not_null(s.int())?),
            TUT_OPEN => p.open_tutorial(not_null(s.int())?),
            IF_OPENMAIN_SIDE => {
                let [main, side] = s.many();
                p.open_main_side(not_null(main)?, not_null(side)?);
            }
            IF_OPENOVERLAY => {
                let com = s.int();
                p.open_overlay(&types, com);
            }
            IF_ADDRESUMEBUTTON => p.resume_buttons.push(s.int()),
            IF_SETTAB => {
                let [com, tab] = s.many();
                p.set_tab(com, not_null(tab)?);
            }
            IF_SETTABACTIVE => {
                let tab = not_null(s.int())?;
                p.send(out::IF_SETTAB_ACTIVE, |w| w.p1(tab));
            }
            TUT_FLASH => {
                let tab = not_null(s.int())?;
                p.send(out::TUT_FLASH, |w| w.p1(tab));
            }
            MINIMAP_TOGGLE => {
                let kind = not_null(s.int())?;
                p.send(out::MINIMAP_TOGGLE, |w| w.p1(kind));
            }
            IF_SETCOLOUR => {
                let [com, c] = s.many();
                not_null(com)?; not_null(c)?;
                p.send_shorts(out::IF_SETCOLOUR, &[com, (c >> 19 & 31) << 10 | (c >> 11 & 31) << 5 | c >> 3 & 31]);
            }
            IF_SETHIDE => {
                let [com, hide] = s.many();
                not_null(com)?; not_null(hide)?;
                p.send(out::IF_SETHIDE, |w| {
                    w.p2(com);
                    w.p1((hide == 1).into());
                });
            }
            IF_SETMODEL => {
                let [com, model] = s.many();
                p.send_shorts(out::IF_SETMODEL, &[not_null(com)?, not_null(model)?]);
            }
            IF_SETNPCHEAD => {
                let [com, npc] = s.many();
                p.send_shorts(out::IF_SETNPCHEAD, &[not_null(com)?, check(&types.npcs, npc, "Npc")?]);
            }
            IF_SETOBJECT => {
                let [com, obj, scale] = s.many();
                p.send_shorts(out::IF_SETOBJECT, &[not_null(com)?, check(&types.objs, obj, "Obj")?, not_null(scale)?]);
            }
            IF_SETTEXT => {
                let text = carry_colours(&s.str());
                let com = not_null(s.int())?;
                p.send(out::IF_SETTEXT, |w| {
                    w.p2(com);
                    w.pstr(&text);
                });
            }
            SET_PLAYER_OP => {
                let text = s.str();
                let [index, primary] = s.many();
                within(index, 1, 8, "PlayerOpIndex")?; within(primary, 0, 7, "PlayerOpState")?;
                p.send(out::SET_PLAYER_OP, |w| {
                    w.p1(index);
                    w.p1(primary);
                    w.pstr(&text);
                });
            }
            SOUND_SYNTH => {
                let [synth, loops, delay] = s.many();
                not_null(synth)?;
                if !p.low_memory {
                    p.send(out::SYNTH_SOUND, |w| {
                        w.p2(synth);
                        w.p1(loops);
                        w.p2(delay);
                    });
                }
            }
            MIDI_SONG => {
                let song = s.int();
                if !p.low_memory {
                    p.send_shorts(out::MIDI_SONG, &[song]);
                }
            }
            MIDI_JINGLE => {
                let song = s.int();
                if !p.low_memory {
                    p.send_shorts(out::MIDI_JINGLE, &[song, types.song(song).unwrap_or(0.0) as i32]);
                }
            }
            _ => return Err("is not implemented".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_on() {
        assert_eq!(carry_colours("@red@a\\nb\\n@str@c\\nd"), "@red@a\\n@red@b\\n@str@@bla@c\\nd");
        assert_eq!(carry_colours("a@blu@b\\nc@gre@d\\ne"), "a@blu@b\\n@blu@c@gre@d\\n@gre@e");
        assert_eq!(carry_colours("no colours\\nhere"), "no colours\\nhere");
    }
    #[test]
    fn other_bodies() {
        assert_eq!([0, 10, 18, 26, 33, 36, 42].map(to_female), [45, -1, 56, 61, 67, 70, 79]);
        assert_eq!([45, 46, 56, 61, 67, 70, 79].map(to_male), [0, 0, 18, 26, 33, 36, 42]);
    }
}
