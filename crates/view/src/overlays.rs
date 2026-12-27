//! What is written over the scene: speech, health, icons, private messages.

use crate::{
    interface::Painter,
    local::Local,
    panels,
    stage::{Stage, npc_code, player_code},
};
use lc_client::{Chat, Entity, Hint, MessageKind, Npc, Player};
use lc_render::Wave;

const BLACK: u32 = 0;
const RED: u32 = 0xff0000;
const GREEN: u32 = 0x00ff00;
const YELLOW: u32 = 0xffff00;
const CYAN: u32 = 0x00ffff;
const WHITE: u32 = 0xffffff;
const CHAT_COLOURS: [u32; 6] = [YELLOW, RED, GREEN, CYAN, 0xff00ff, WHITE];
/// Cycles that speech lasts, and how much of it can show at once.
const CHAT_CYCLES: i64 = 150;
const MAX_CHATS: usize = 50;
/// The own player in the numbering of [`Stage`].
const SELF_INDEX: u16 = 2047;

struct Speech<'a> {
    chat: &'a Chat,
    x: i32,
    y: i32,
    half_width: i32,
}

/// The first half of every 20 cycles.
fn blink(cycle: i64) -> bool {
    cycle % 20 < 10
}

/// Colour of speech that has been showing for `age` cycles. The original adds up colours as plain
/// numbers, so channels may run into each other.
fn colour(kind: u8, age: i64, cycle: i64) -> u32 {
    let flash = |a, b| if blink(cycle) { a } else { b };
    let (part, step) = (age / 50, (age % 50) as i32);
    let mix = |base: u32, by: i32| (base as i32 + step * by) as u32;
    match (kind, part) {
        (..=5, _) => CHAT_COLOURS[kind as usize],
        (6, _) => flash(RED, YELLOW),
        (7, _) => flash(0x0000ff, CYAN),
        (8, _) => flash(0x00b000, 0x80ff80),
        (9, 0) => mix(RED, 1280),
        (9, 1) => mix(YELLOW, -327_680),
        (9, 2) => mix(GREEN, 5),
        (10, 0) => mix(RED, 5),
        (10, 1) => mix(0xff00ff, -327_680),
        (10, 2) => mix(0x0000ff, 327_680 - 5),
        (11, 0) => mix(WHITE, -327_685),
        (11, 1) => mix(GREEN, 327_685),
        (11, 2) => mix(WHITE, -327_680),
        _ => YELLOW,
    }
}

/// Draws what belongs to players and NPCs, and the arrow of a hint.
pub(crate) fn entities<'a>(p: &mut Painter<'a>, stage: &Stage) {
    let game = p.game;
    let mut speech = Vec::new();
    if game.me.appearance.is_some() {
        player(p, stage, &game.me, SELF_INDEX, &mut speech);
    }
    for other in game.players.iter().filter(|o| o.appearance.is_some()) {
        player(p, stage, other, other.index, &mut speech);
    }
    for n in &game.npcs {
        npc(p, stage, n, &mut speech);
    }
    say(p, speech);
    if let Some(Hint::Tile { x, z, offset, height }) = game.hint
        && blink(p.cycle)
        && let Some(at) = stage.project(game, (x * 128 + offset.0 as i32, z * 128 + offset.1 as i32), height as i32 * 2)
    {
        icon(p, 2, at, 28);
    }
}

fn icon(p: &mut Painter, index: usize, (x, y): (i32, i32), above: i32) {
    if let Some(sprite) = p.art.head_icons.get(index) {
        sprite.draw(p.canvas, x - 12, y - above);
    }
}

fn player<'a>(p: &mut Painter<'a>, stage: &Stage, player: &'a Player, index: u16, speech: &mut Vec<Speech<'a>>) {
    let height = stage.height(player_code(index));
    let icons = player.appearance.as_ref().map_or(0, |a| a.headicons);
    let hinted = index != SELF_INDEX && p.game.hint == Some(Hint::Player(index));
    if (icons != 0 || hinted)
        && let Some(at) = stage.project(p.game, player.entity.motion().fine, height + 15)
    {
        let mut above = 30;
        for i in (0..8).filter(|i| icons & 1 << i != 0) {
            icon(p, i, at, above);
            above -= 25;
        }
        if hinted {
            icon(p, 7, at, above);
        }
    }
    let heard = match p.game.chat_modes[0] {
        0 | 3 => true,
        1 => panels::is_friend(p.game, player.name()),
        _ => false,
    };
    body(p, stage, &player.entity, height, heard, speech);
}

fn npc<'a>(p: &mut Painter<'a>, stage: &Stage, npc: &'a Npc, speech: &mut Vec<Speech<'a>>) {
    let height = stage.height(npc_code(npc.index));
    let shown = p.assets.config.npcs.get(npc.kind as usize).and_then(|k| usize::try_from(k.headicon).ok());
    let hinted = p.game.hint == Some(Hint::Npc(npc.index)) && blink(p.cycle);
    if (shown.is_some() || hinted)
        && let Some(at) = stage.project(p.game, npc.entity.motion().fine, height + 15)
    {
        if let Some(shown) = shown {
            icon(p, shown, at, 30);
        }
        if hinted {
            icon(p, 2, at, 28);
        }
    }
    body(p, stage, &npc.entity, height, true, speech);
}

fn body<'a>(p: &mut Painter<'a>, stage: &Stage, e: &'a Entity, height: i32, heard: bool, speech: &mut Vec<Speech<'a>>) {
    if let Some(chat) = e.motion().chat.as_deref().filter(|c| heard && c.until > p.cycle)
        && speech.len() < MAX_CHATS
        && let Some((x, y)) = stage.project(p.game, e.motion().fine, height)
    {
        speech.push(Speech { chat, x, y, half_width: p.art.fonts[2].width(&chat.text) / 2 });
    }
    if e.combat_until > p.cycle
        && let Some((x, y)) = stage.project(p.game, e.motion().fine, height + 15)
    {
        let full = (e.health as i32 * 30 / (e.total_health as i32).max(1)).min(30);
        p.canvas.fill_rect(x - 15, y - 3, full, 5, GREEN);
        p.canvas.fill_rect(x - 15 + full, y - 3, 30 - full, 5, RED);
    }
    for (hit, (dx, dy)) in e.motion().hits.iter().zip([(0, 0), (0, -20), (-15, -10), (15, -10)]) {
        if hit.until > p.cycle
            && let Some((x, y)) = stage.project(p.game, e.motion().fine, height / 2)
        {
            let (x, y, text) = (x + dx, y + dy, hit.damage.to_string());
            if let Some(mark) = p.art.hit_marks.get(hit.kind as usize) {
                mark.draw(p.canvas, x - 12, y - 12);
            }
            p.art.fonts[0].draw_centred(p.canvas, &text, x, y + 4, BLACK);
            p.art.fonts[0].draw_centred(p.canvas, &text, x - 1, y + 3, WHITE);
        }
    }
}

/// Writes speech, moving it up where it would cover what is already there.
fn say(p: &mut Painter, mut speech: Vec<Speech>) {
    let font = &p.art.fonts[2];
    let height = font.height;
    let plain = panels::setting(p.game, p.assets, 6) != 0;
    for i in 0..speech.len() {
        let (above, rest) = speech.split_at_mut(i);
        let s = &mut rest[0];
        while let Some(o) = above.iter().find(|o| {
            s.y + 2 > o.y - height && s.y - height < o.y + 2 && s.x - s.half_width < o.x + o.half_width && s.x + s.half_width > o.x - o.half_width && o.y - height < s.y
        }) {
            s.y = o.y - height;
        }
        let (x, y, text) = (s.x, s.y, &*s.chat.text);
        if plain {
            font.draw_centred(p.canvas, text, x, y + 1, BLACK);
            font.draw_centred(p.canvas, text, x, y, YELLOW);
            continue;
        }
        let age = CHAT_CYCLES - (s.chat.until - p.cycle);
        let layers = [(y + 1, BLACK), (y, colour(s.chat.colour, age, p.cycle))];
        let (age, phase) = (age as i32, p.cycle as i32);
        match s.chat.effect {
            1 => layers.iter().for_each(|&(y, rgb)| font.draw_wave(p.canvas, text, x, y, rgb, phase, Wave::Vertical)),
            2 => layers.iter().for_each(|&(y, rgb)| font.draw_wave(p.canvas, text, x, y, rgb, phase, Wave::Both)),
            3 => layers.iter().for_each(|&(y, rgb)| font.draw_wave(p.canvas, text, x, y, rgb, phase, Wave::Shake { age })),
            4 => {
                let left = x + 50 - age * (font.width(text) + 100) / CHAT_CYCLES as i32;
                p.canvas.set_clip(x - 50, 0, x + 50, 334);
                layers.iter().for_each(|&(y, rgb)| font.draw(p.canvas, text, left, y, rgb));
                p.canvas.reset_clip();
            }
            5 => {
                let slide = if age < 25 { age - 25 } else { (age - 125).max(0) };
                p.canvas.set_clip(0, y - height - 1, 512, y + 5);
                layers.iter().for_each(|&(y, rgb)| font.draw_centred(p.canvas, text, x, y + slide, rgb));
                p.canvas.reset_clip();
            }
            _ => layers.iter().for_each(|&(y, rgb)| font.draw_centred(p.canvas, text, x, y, rgb)),
        }
    }
}

/// Private messages over the game, if the player wants them there.
pub(crate) fn private_messages(p: &mut Painter) {
    if !panels::splits_private(p.game, p.assets) {
        return;
    }
    let font = &p.art.fonts[1];
    let first = p.game.reboot_at.is_some() as i32;
    let messages = p.game.messages.iter().rev().take(100).filter(|m| panels::passes(p.game, m, true, true));
    for (line, m) in (first..5).zip(messages) {
        let y = 329 - line * 13;
        let mut x = 4;
        let text = match m.kind {
            MessageKind::PrivateFrom | MessageKind::StaffPrivateFrom(_) => {
                font.draw(p.canvas, "From", x, y, BLACK);
                font.draw(p.canvas, "From", x, y - 1, CYAN);
                x = panels::crown(p.canvas, p.art, m.kind, x + font.tagged_width("From "), y);
                format!("{}: {}", m.sender, m.text)
            }
            MessageKind::PrivateTo => format!("To {}: {}", m.sender, m.text),
            _ => m.text.clone(),
        };
        font.draw(p.canvas, &text, x, y, BLACK);
        font.draw(p.canvas, &text, x, y - 1, CYAN);
    }
}

/// The cross where the player clicked: yellow for walking, red for using something.
pub(crate) fn cross(p: &mut Painter, local: &Local) {
    if let Some(c) = &local.cross
        && let Some(sprite) = p.art.crosses.get(((p.cycle - c.start) / 5) as usize + if c.used { 4 } else { 0 })
        && p.cycle - c.start < 20
    {
        sprite.draw(p.canvas, c.at.0 - 12, c.at.1 - 12);
    }
}

/// The icon of a place where many may fight one, and the time until the server restarts.
pub(crate) fn status(p: &mut Painter) {
    if p.game.multi_combat {
        icon(p, 1, (472 + 12, 296), 0);
    }
    if let Some(at) = p.game.reboot_at {
        let seconds = (at - p.cycle).max(0) / 50;
        p.art.fonts[1].draw(p.canvas, &format!("System update in: {}:{:02}", seconds / 60, seconds % 60), 4, 329, YELLOW);
    }
}

#[cfg(test)]
mod tests {
    use super::colour;

    #[test]
    fn colours_of_speech() {
        assert_eq!(colour(0, 10, 0), 0xffff00);
        assert_eq!([0, 49, 50, 99, 100, 149].map(|age| colour(9, age, 0)), [0xff0000, 0xfff500, 0xffff00, 0x0aff00, 0x00ff00, 0x00fff5]);
        assert_eq!([colour(6, 0, 9), colour(6, 0, 10)], [0xff0000, 0xffff00]);
    }
}
