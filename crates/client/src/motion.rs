//! Per-cycle movement and animation, for sessions that are drawn.

use crate::{Entity, Game, Target};
use lc_cache::config::{Configs, MoveMode, SeqType};

/// Turns a direction in units into the client's 2048-step angle.
fn yaw_towards(dx: i32, dz: i32) -> i32 {
    ((dx as f64).atan2(dz as f64) * 325.949) as i32 & 0x7ff
}

fn delay(seq: &SeqType, frame: i32) -> i32 {
    seq.frames.get(frame as usize).map_or(1, |f| if f.delay == 0 { 1 } else { f.delay })
}

pub(crate) fn advance(game: &mut Game, now: i64, config: &Configs) {
    // Targets are looked up by index, so positions are gathered before anything is borrowed mutably.
    let find = |target: Option<Target>, game: &Game| match target? {
        Target::Npc(i) => game.npc(i).map(|n| n.entity.fine),
        Target::Player(i) => game.player(i).map(|p| p.entity.fine),
    };
    let base = game.base;
    let target = find(game.me.entity.facing, game);
    move_entity(&mut game.me.entity, target, base, 12, now, config);
    for i in 0..game.players.len() {
        let target = find(game.players[i].entity.facing, game);
        move_entity(&mut game.players[i].entity, target, base, 1, now, config);
    }
    for i in 0..game.npcs.len() {
        let target = find(game.npcs[i].entity.facing, game);
        move_entity(&mut game.npcs[i].entity, target, base, 1, now, config);
    }
}

fn move_entity(e: &mut Entity, target: Option<(i32, i32)>, base: (i32, i32), margin: i32, now: i64, config: &Configs) {
    let near = |v: i32, base: i32| (margin * 128..(104 - margin) * 128).contains(&(v - base * 128));
    if !near(e.fine.0, base.0) || !near(e.fine.1, base.1) {
        e.anim = -1;
        e.spotanim = None;
        e.exact = None;
        e.fine = e.tile_centre((e.route[0].x, e.route[0].z));
        e.abort_route();
    }
    let mut anim = e.anims.ready;
    match e.exact.as_deref().copied() {
        Some(m) if m.reach_from > now => {
            let left = (m.reach_from - now) as i32;
            let (x, z) = e.tile_centre(m.from);
            e.fine.0 += (x - e.fine.0) / left;
            e.fine.1 += (z - e.fine.1) / left;
            e.anim_delay_move = 0;
            e.dst_yaw = exact_yaw(m.facing, e.dst_yaw);
        }
        Some(m) if m.reach_to >= now => {
            let seq = config.seqs.get(e.anim as usize);
            if m.reach_to == now || seq.is_none_or(|s| e.anim_delay != 0 || e.anim_cycle + 1 > delay(s, e.anim_frame)) {
                let duration = ((m.reach_to - m.reach_from) as i32).max(1);
                let done = (now - m.reach_from) as i32;
                let (from, to) = (e.tile_centre(m.from), e.tile_centre(m.to));
                let mix = |a: i32, b: i32| ((a as i64 * (duration - done) as i64 + b as i64 * done as i64) / duration as i64) as i32;
                e.fine = (mix(from.0, to.0), mix(from.1, to.1));
            }
            e.anim_delay_move = 0;
            e.dst_yaw = exact_yaw(m.facing, e.dst_yaw);
            e.yaw = e.dst_yaw;
        }
        _ => {
            e.exact = None;
            anim = walk(e, config);
        }
    }
    e.move_anim = face(e, target, anim);
    animate(e, now, config);
}

fn exact_yaw(facing: u8, otherwise: i32) -> i32 {
    [1024, 1536, 0, 512].get(facing as usize).copied().unwrap_or(otherwise)
}

/// Moves along the route and returns the animation to do it with.
fn walk(e: &mut Entity, config: &Configs) -> i32 {
    let ready = e.anims.ready;
    if e.route_len == 0 {
        e.anim_delay_move = 0;
        return ready;
    }
    if e.anim_delay == 0
        && let Some(seq) = config.seqs.get(e.anim as usize)
    {
        let mode = if e.preanim_route_len > 0 { seq.preanim_move } else { seq.postanim_move };
        if mode == MoveMode::DelayMove {
            e.anim_delay_move += 1;
            return ready;
        }
    }
    let step = e.route[e.route_len - 1];
    let to = e.tile_centre((step.x, step.z));
    let (dx, dz) = (to.0 - e.fine.0, to.1 - e.fine.1);
    if dx.abs() > 256 || dz.abs() > 256 {
        e.fine = to;
        return ready;
    }
    e.dst_yaw = match (dx.signum(), dz.signum()) {
        (1, 1) => 1280,
        (1, -1) => 1792,
        (1, _) => 1536,
        (-1, 1) => 768,
        (-1, -1) => 256,
        (-1, _) => 512,
        (_, 1) => 1024,
        _ => 0,
    };
    let mut turn = (e.dst_yaw - e.yaw) & 0x7ff;
    if turn > 1024 {
        turn -= 2048;
    }
    let mut anim = match turn {
        -256..=256 => e.anims.walk,
        257..768 => e.anims.walk_right,
        -768..-256 => e.anims.walk_left,
        _ => e.anims.walk_back,
    };
    if anim == -1 {
        anim = e.anims.walk;
    }

    let mut speed = if e.yaw != e.dst_yaw && e.facing.is_none() && e.turnspeed != 0 { 2 } else { 4 };
    if e.route_len > 2 {
        speed = 6;
    }
    if e.route_len > 3 {
        speed = 8;
    }
    if e.anim_delay_move > 0 && e.route_len > 1 {
        speed = 8;
        e.anim_delay_move -= 1;
    }
    if step.run {
        speed *= 2;
    }
    if speed >= 8 && anim == e.anims.walk && e.anims.run != -1 {
        anim = e.anims.run;
    }
    e.fine.0 += dx.clamp(-speed, speed);
    e.fine.1 += dz.clamp(-speed, speed);
    if e.fine == to {
        e.route_len -= 1;
        e.preanim_route_len = e.preanim_route_len.saturating_sub(1);
    }
    anim
}

fn face(e: &mut Entity, target: Option<(i32, i32)>, mut anim: i32) -> i32 {
    if e.turnspeed == 0 {
        return anim;
    }
    if let Some((x, z)) = target.filter(|&t| t != e.fine) {
        e.dst_yaw = yaw_towards(e.fine.0 - x, e.fine.1 - z);
    }
    if e.face_square != (0, 0) && (e.route_len == 0 || e.anim_delay_move > 0) {
        let (dx, dz) = (e.fine.0 - e.face_square.0 as i32 * 64, e.fine.1 - e.face_square.1 as i32 * 64);
        if (dx, dz) != (0, 0) {
            e.dst_yaw = yaw_towards(dx, dz);
        }
        e.face_square = (0, 0);
    }
    let left = (e.dst_yaw - e.yaw) & 0x7ff;
    if left != 0 {
        if left < e.turnspeed || left > 2048 - e.turnspeed {
            e.yaw = e.dst_yaw;
        } else if left > 1024 {
            e.yaw -= e.turnspeed;
        } else {
            e.yaw += e.turnspeed;
        }
        e.yaw &= 0x7ff;
        if anim == e.anims.ready && e.yaw != e.dst_yaw {
            anim = if e.anims.turn != -1 { e.anims.turn } else { e.anims.walk };
        }
    }
    anim
}

fn animate(e: &mut Entity, now: i64, config: &Configs) {
    e.needs_forward_padding = false;
    if let Some(seq) = config.seqs.get(e.move_anim as usize) {
        let count = seq.frames.len() as i32;
        e.move_anim_cycle += 1;
        if e.move_anim_frame < count && e.move_anim_cycle > delay(seq, e.move_anim_frame) {
            e.move_anim_cycle = 0;
            e.move_anim_frame += 1;
        }
        if e.move_anim_frame >= count {
            e.move_anim_cycle = 0;
            e.move_anim_frame = 0;
        }
    }

    if let Some(spot) = e.spotanim.as_mut().filter(|s| now >= s.start) {
        spot.frame = spot.frame.max(0);
        spot.cycle += 1;
        if let Some(seq) = config.spots.get(spot.id as usize).and_then(|s| config.seqs.get(s.anim as usize)) {
            while spot.frame < seq.frames.len() as i32 && spot.cycle > delay(seq, spot.frame) {
                spot.cycle -= delay(seq, spot.frame);
                spot.frame += 1;
            }
            if spot.frame >= seq.frames.len() as i32 {
                e.spotanim = None;
            }
        }
    }

    let Some(seq) = config.seqs.get(e.anim as usize) else {
        e.anim_delay = (e.anim_delay - 1).max(0);
        return;
    };
    if e.anim_delay <= 1 && seq.preanim_move == MoveMode::DelayOrAbortAnim && e.preanim_route_len > 0 && e.exact.is_none() {
        e.anim_delay = 1;
        return;
    }
    if e.anim_delay > 0 {
        e.anim_delay -= 1;
        return;
    }
    let count = seq.frames.len() as i32;
    e.anim_cycle += 1;
    while e.anim_frame < count && e.anim_cycle > delay(seq, e.anim_frame) {
        e.anim_cycle -= delay(seq, e.anim_frame);
        e.anim_frame += 1;
    }
    if e.anim_frame >= count {
        e.anim_frame -= seq.loops;
        e.anim_loop += 1;
        if e.anim_loop >= seq.maxloops || !(0..count).contains(&e.anim_frame) {
            e.anim = -1;
        }
    }
    e.needs_forward_padding = seq.reachforward;
}
