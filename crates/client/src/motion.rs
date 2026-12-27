//! Per-cycle movement and animation, for sessions that are drawn.

use crate::{Entity, Game, Motion, Target};
use lc_cache::config::{Configs, MoveMode};

/// Turns a direction in units into the client's 2048-step angle.
fn yaw_towards(dx: i32, dz: i32) -> i32 {
    ((dx as f64).atan2(dz as f64) * 325.949) as i32 & 0x7ff
}

pub(crate) fn advance(game: &mut Game, now: i64, config: &Configs) {
    // Targets are looked up by index, so positions are gathered before anything is borrowed mutably.
    let find = |target: Option<Target>, game: &Game| match target? {
        Target::Npc(i) => game.npc(i).map(|n| n.entity.motion().fine),
        Target::Player(i) => game.player(i).map(|p| p.entity.motion().fine),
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
    // Put back below.
    let Some(mut motion) = e.motion.take() else { return };
    let m = &mut *motion;
    let near = |v: i32, base: i32| (margin * 128..(104 - margin) * 128).contains(&(v - base * 128));
    if !near(m.fine.0, base.0) || !near(m.fine.1, base.1) {
        e.anim = -1;
        e.spotanim = None;
        m.exact = None;
        m.fine = e.tile_centre((m.route[0].x, m.route[0].z));
        m.abort_route();
    }
    let mut anim = m.anims.ready;
    match m.exact.as_deref().copied() {
        Some(x) if x.reach_from > now => {
            let left = (x.reach_from - now) as i32;
            let from = e.tile_centre(x.from);
            m.fine.0 += (from.0 - m.fine.0) / left;
            m.fine.1 += (from.1 - m.fine.1) / left;
            m.anim_delay_move = 0;
            m.dst_yaw = exact_yaw(x.facing, m.dst_yaw);
        }
        Some(x) if x.reach_to >= now => {
            let seq = config.seqs.get(e.anim as usize);
            if x.reach_to == now || seq.is_none_or(|s| m.anim_delay != 0 || m.anim_cycle + 1 > config.delay(s, m.anim_frame)) {
                let duration = ((x.reach_to - x.reach_from) as i32).max(1);
                let done = (now - x.reach_from) as i32;
                let (from, to) = (e.tile_centre(x.from), e.tile_centre(x.to));
                let mix = |a: i32, b: i32| ((a as i64 * (duration - done) as i64 + b as i64 * done as i64) / duration as i64) as i32;
                m.fine = (mix(from.0, to.0), mix(from.1, to.1));
            }
            m.anim_delay_move = 0;
            m.dst_yaw = exact_yaw(x.facing, m.dst_yaw);
            m.yaw = m.dst_yaw;
        }
        _ => {
            m.exact = None;
            anim = walk(e, m, config);
        }
    }
    m.move_anim = face(m, target, anim);
    animate(e, m, now, config);
    e.motion = Some(motion);
}

fn exact_yaw(facing: u8, otherwise: i32) -> i32 {
    [1024, 1536, 0, 512].get(facing as usize).copied().unwrap_or(otherwise)
}

/// Moves along the route and returns the animation to do it with.
fn walk(e: &Entity, m: &mut Motion, config: &Configs) -> i32 {
    let ready = m.anims.ready;
    if m.route_len == 0 {
        m.anim_delay_move = 0;
        return ready;
    }
    if m.anim_delay == 0
        && let Some(seq) = config.seqs.get(e.anim as usize)
    {
        let mode = if m.preanim_route_len > 0 { seq.preanim_move } else { seq.postanim_move };
        if mode == MoveMode::DelayMove {
            m.anim_delay_move += 1;
            return ready;
        }
    }
    let step = m.route[m.route_len - 1];
    let to = e.tile_centre((step.x, step.z));
    let (dx, dz) = (to.0 - m.fine.0, to.1 - m.fine.1);
    if dx.abs() > 256 || dz.abs() > 256 {
        m.fine = to;
        return ready;
    }
    m.dst_yaw = match (dx.signum(), dz.signum()) {
        (1, 1) => 1280,
        (1, -1) => 1792,
        (1, _) => 1536,
        (-1, 1) => 768,
        (-1, -1) => 256,
        (-1, _) => 512,
        (_, 1) => 1024,
        _ => 0,
    };
    let mut turn = (m.dst_yaw - m.yaw) & 0x7ff;
    if turn > 1024 {
        turn -= 2048;
    }
    let mut anim = match turn {
        -256..=256 => m.anims.walk,
        257..768 => m.anims.walk_right,
        -768..-256 => m.anims.walk_left,
        _ => m.anims.walk_back,
    };
    if anim == -1 {
        anim = m.anims.walk;
    }

    let mut speed = if m.yaw != m.dst_yaw && e.facing.is_none() && m.turnspeed != 0 { 2 } else { 4 };
    if m.route_len > 2 {
        speed = 6;
    }
    if m.route_len > 3 {
        speed = 8;
    }
    if m.anim_delay_move > 0 && m.route_len > 1 {
        speed = 8;
        m.anim_delay_move -= 1;
    }
    if step.run {
        speed *= 2;
    }
    if speed >= 8 && anim == m.anims.walk && m.anims.run != -1 {
        anim = m.anims.run;
    }
    m.fine.0 += dx.clamp(-speed, speed);
    m.fine.1 += dz.clamp(-speed, speed);
    if m.fine == to {
        m.route_len -= 1;
        m.preanim_route_len = m.preanim_route_len.saturating_sub(1);
    }
    anim
}

fn face(m: &mut Motion, target: Option<(i32, i32)>, mut anim: i32) -> i32 {
    if m.turnspeed == 0 {
        return anim;
    }
    if let Some((x, z)) = target.filter(|&t| t != m.fine) {
        m.dst_yaw = yaw_towards(m.fine.0 - x, m.fine.1 - z);
    }
    if m.face_square != (0, 0) && (m.route_len == 0 || m.anim_delay_move > 0) {
        let (dx, dz) = (m.fine.0 - m.face_square.0 as i32 * 64, m.fine.1 - m.face_square.1 as i32 * 64);
        if (dx, dz) != (0, 0) {
            m.dst_yaw = yaw_towards(dx, dz);
        }
        m.face_square = (0, 0);
    }
    let left = (m.dst_yaw - m.yaw) & 0x7ff;
    if left != 0 {
        if left < m.turnspeed || left > 2048 - m.turnspeed {
            m.yaw = m.dst_yaw;
        } else if left > 1024 {
            m.yaw -= m.turnspeed;
        } else {
            m.yaw += m.turnspeed;
        }
        m.yaw &= 0x7ff;
        if anim == m.anims.ready && m.yaw != m.dst_yaw {
            anim = if m.anims.turn != -1 { m.anims.turn } else { m.anims.walk };
        }
    }
    anim
}

fn animate(e: &mut Entity, m: &mut Motion, now: i64, config: &Configs) {
    m.needs_forward_padding = false;
    if let Some(seq) = config.seqs.get(m.move_anim as usize) {
        let count = seq.frames.len() as i32;
        m.move_anim_cycle += 1;
        if m.move_anim_frame < count && m.move_anim_cycle > config.delay(seq, m.move_anim_frame) {
            m.move_anim_cycle = 0;
            m.move_anim_frame += 1;
        }
        if m.move_anim_frame >= count {
            m.move_anim_cycle = 0;
            m.move_anim_frame = 0;
        }
    }

    if let Some(spot) = e.spotanim.as_mut().filter(|s| now >= s.start) {
        spot.frame = spot.frame.max(0);
        spot.cycle += 1;
        if let Some(seq) = config.spots.get(spot.id as usize).and_then(|s| config.seqs.get(s.anim as usize)) {
            while spot.frame < seq.frames.len() as i32 && spot.cycle > config.delay(seq, spot.frame) {
                spot.cycle -= config.delay(seq, spot.frame);
                spot.frame += 1;
            }
            if spot.frame >= seq.frames.len() as i32 {
                e.spotanim = None;
            }
        }
    }

    let Some(seq) = config.seqs.get(e.anim as usize) else {
        m.anim_delay = (m.anim_delay - 1).max(0);
        return;
    };
    if m.anim_delay <= 1 && seq.preanim_move == MoveMode::DelayOrAbortAnim && m.preanim_route_len > 0 && m.exact.is_none() {
        m.anim_delay = 1;
        return;
    }
    if m.anim_delay > 0 {
        m.anim_delay -= 1;
        return;
    }
    let count = seq.frames.len() as i32;
    m.anim_cycle += 1;
    while m.anim_frame < count && m.anim_cycle > config.delay(seq, m.anim_frame) {
        m.anim_cycle -= config.delay(seq, m.anim_frame);
        m.anim_frame += 1;
    }
    if m.anim_frame >= count {
        m.anim_frame -= seq.loops;
        m.anim_loop += 1;
        if m.anim_loop >= seq.maxloops || !(0..count).contains(&m.anim_frame) {
            e.anim = -1;
        }
    }
    m.needs_forward_padding = seq.reachforward;
}
