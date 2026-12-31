//! The fixed parts of the screen around the game: border, tabs, chat modes, chat and minimap.

use crate::{Art, interface::Painter, local::Prompt};
use lc_client::{Game, Hint, Message, MessageKind};
use lc_render::{Canvas, Sprite, cos, sin};

const BLACK: u32 = 0;
const BLUE: u32 = 0x0000ff;
const DARK_BLUE: u32 = 0x000080;
const DARK_RED: u32 = 0x800000;

/// Visible height of the chat history.
pub(crate) const CHAT_HEIGHT: i32 = 77;
pub(crate) const LINE: i32 = 14;

/// Flashing things show during half of each 20 cycles.
pub(crate) fn blink(cycle: i64) -> bool {
    cycle % 20 < 10
}

/// Where the icon of each tab goes, by tab. Tab 7 has none.
const TAB_ICONS: [Option<(usize, i32, i32)>; 14] = [
    Some((0, 29, 13)),
    Some((1, 53, 11)),
    Some((2, 82, 11)),
    Some((3, 115, 12)),
    Some((4, 153, 13)),
    Some((5, 180, 11)),
    Some((6, 208, 13)),
    None,
    Some((7, 74, 2)),
    Some((8, 102, 3)),
    Some((9, 137, 4)),
    Some((10, 174, 2)),
    Some((11, 201, 2)),
    Some((12, 226, 2)),
];

/// Draws the upper (tabs 0 to 6) or the lower strip of tabs.
pub(crate) fn tabs(canvas: &mut Canvas, art: &Art, game: &Game, cycle: i64, lower: bool) {
    let (back, tabs) = if lower { (&art.bottom_tabs, 7..14) } else { (&art.top_tabs, 0..7) };
    back.draw(canvas, 0, 0);
    let ui = &game.ui;
    if ui.side.is_some() {
        return;
    }
    let active = ui.active_tab as usize;
    if tabs.contains(&active) && ui.tabs[active].is_some() {
        let stone = &art.stones[active];
        stone.sprite.draw(canvas, stone.x, stone.y);
    }
    for tab in tabs {
        let shown = ui.tabs[tab].is_some() && (ui.flashing_tab != Some(tab as u8) || blink(cycle));
        if let Some((icon, x, y)) = TAB_ICONS[tab].filter(|_| shown) {
            art.tab_icons[icon].draw(canvas, x, y);
        }
    }
}

pub(crate) fn chat_modes(canvas: &mut Canvas, art: &Art, game: &Game) {
    art.modes_back.draw(canvas, 0, 0);
    let font = &art.fonts[1];
    for (name, x, mode) in [("Public chat", 55, 0), ("Private chat", 184, 1), ("Trade/compete", 324, 2)] {
        font.draw_tagged_centred(canvas, name, x, 28, 0xffffff, true);
        let (state, rgb) = match game.chat_modes[mode] {
            0 => ("On", 0x00ff00),
            1 => ("Friends", 0xffff00),
            2 => ("Off", 0xff0000),
            _ => ("Hide", 0x00ffff),
        };
        font.draw_tagged_centred(canvas, state, x, 41, rgb, true);
    }
    font.draw_tagged_centred(canvas, "Report abuse", 458, 33, 0xffffff, true);
}

/// Friends, and the player.
pub(crate) fn is_friend(game: &Game, name: &str) -> bool {
    game.friends.iter().any(|f| f.name.eq_ignore_ascii_case(name)) || game.me.name().eq_ignore_ascii_case(name)
}

/// Whether private messages show over the game instead of in the chat.
pub(crate) fn splits_private(game: &Game, assets: &lc_cache::Assets) -> bool {
    setting(game, assets, 8) != 0
}

/// Value of the varp that holds a client setting.
pub fn setting(game: &Game, assets: &lc_cache::Assets, code: i32) -> i32 {
    let varp = assets.config.varps.iter().position(|v| v.clientcode == code);
    varp.and_then(|v| game.varps.get(v)).copied().unwrap_or(0)
}

/// Whether the filters let a message through to the chat history or, if `split`, to the private
/// messages over the game.
pub(crate) fn passes(game: &Game, m: &Message, split: bool, over_game: bool) -> bool {
    let mode = |i: usize| match game.chat_modes[i] {
        0 => true,
        1 => is_friend(game, &m.sender),
        _ => false,
    };
    let private = split == over_game;
    match m.kind {
        MessageKind::Game | MessageKind::StaffPublic(_) => !over_game,
        MessageKind::Public => !over_game && mode(0),
        MessageKind::StaffPrivateFrom(_) => private,
        MessageKind::PrivateFrom => private && mode(1),
        MessageKind::PrivateTo | MessageKind::FriendStatus => private && game.chat_modes[1] < 2,
        MessageKind::TradeRequest | MessageKind::DuelRequest => !over_game && mode(2),
    }
}

/// The crown of a moderator or administrator.
pub(crate) fn staff_icon(kind: MessageKind) -> Option<usize> {
    match kind {
        MessageKind::StaffPublic(level) | MessageKind::StaffPrivateFrom(level) => Some((level > 1) as usize),
        _ => None,
    }
}

/// Draws the crown, if any, and returns where the name goes.
pub(crate) fn crown(canvas: &mut Canvas, art: &Art, kind: MessageKind, x: i32, y: i32) -> i32 {
    staff_icon(kind).map_or(x, |icon| {
        art.staff_icons[icon].draw(canvas, x, y - 12);
        x + 14
    })
}

/// Draws the chat area. Returns the height of the history.
pub(crate) fn chat(p: &mut Painter, scroll: i32) -> i32 {
    p.art.chat_back.draw(p.canvas, 0, 0);
    let (art, game, local) = (p.art, p.game, p.local);
    let bold = &art.fonts[2];
    let mut ask = |question: &str, answer: &str| {
        bold.draw_centred(p.canvas, question, 239, 40, BLACK);
        bold.draw_centred(p.canvas, answer, 239, 60, DARK_BLUE);
    };
    match &local.prompt {
        Some(Prompt { question, typed, .. }) => ask(question, &format!("{typed}*")),
        None if game.ui.count_dialog => ask("Enter amount:", &format!("{}*", local.count)),
        None => match (&game.ui.tutorial_message, game.ui.chat.or(game.ui.tutorial)) {
            (Some(message), _) => ask(message, "Click to continue"),
            (None, Some(root)) => p.root(root),
            (None, None) => return history(p, scroll),
        },
    }
    0
}

fn history(p: &mut Painter, scroll: i32) -> i32 {
    let (art, game) = (p.art, p.game);
    let font = &art.fonts[1];
    let split = splits_private(game, p.assets);
    p.canvas.set_clip(0, 0, 463, CHAT_HEIGHT);
    let mut lines = 0;
    for m in game.messages.iter().rev().take(100).filter(|m| passes(game, m, split, false)) {
        let y = scroll + 70 - lines * LINE;
        lines += 1;
        if y <= 0 || y >= 110 {
            continue;
        }
        let canvas = &mut *p.canvas;
        let mut named = |mut x: i32, rgb: u32| {
            x = crown(canvas, art, m.kind, x, y);
            font.draw(canvas, &format!("{}:", m.sender), x, y, BLACK);
            font.draw(canvas, &m.text, x + font.tagged_width(&m.sender) + 8, y, rgb);
        };
        match m.kind {
            MessageKind::Game => font.draw(canvas, &m.text, 4, y, BLACK),
            MessageKind::Public | MessageKind::StaffPublic(_) => named(4, BLUE),
            MessageKind::PrivateFrom | MessageKind::StaffPrivateFrom(_) => {
                named(4 + font.tagged_width("From "), DARK_RED);
                font.draw(canvas, "From", 4, y, BLACK);
            }
            MessageKind::TradeRequest => font.draw(canvas, &format!("{} {}", m.sender, m.text), 4, y, 0x800080),
            MessageKind::DuelRequest => font.draw(canvas, &format!("{} {}", m.sender, m.text), 4, y, 0x7e3200),
            MessageKind::FriendStatus => font.draw(canvas, &m.text, 4, y, DARK_RED),
            MessageKind::PrivateTo => {
                let to = format!("To {}", m.sender);
                font.draw(canvas, &format!("{to}:"), 4, y, BLACK);
                font.draw(canvas, &m.text, font.tagged_width(&to) + 12, y, DARK_RED);
            }
        }
    }
    p.canvas.reset_clip();
    let height = (lines * LINE + 7).max(CHAT_HEIGHT + 1);
    p.scrollbar(463, 0, height - scroll - CHAT_HEIGHT, height, CHAT_HEIGHT);
    let name = game.me.name();
    font.draw(p.canvas, &format!("{name}:"), 4, 90, BLACK);
    font.draw(p.canvas, &format!("{}*", p.local.typed), font.tagged_width(&format!("{name}: ")) + 6, 90, BLUE);
    p.canvas.hline(0, CHAT_HEIGHT, 479, BLACK);
    height
}

/// The map image has a margin around the build area, and 4 pixels per tile.
const MAP_MARGIN: i32 = 48;

/// Radians of a compass angle, with the constant that the original uses.
fn radians(angle: i32) -> f64 {
    angle as f64 / 326.11
}

struct Dots<'a> {
    canvas: &'a mut Canvas,
    art: &'a Art,
    /// Sine and cosine, smaller for a larger map.
    turn: (i32, i32),
}

impl Dots<'_> {
    fn turned(&self, dx: i32, dy: i32) -> (i32, i32) {
        let (sin, cos) = self.turn;
        ((dy * sin + dx * cos) >> 16, (dy * cos - dx * sin) >> 16)
    }

    /// Draws something at a distance from the middle, in pixels east and north.
    fn dot(&mut self, sprite: &Sprite, (dx, dy): (i32, i32)) {
        let distance = dx * dx + dy * dy;
        if distance > 6400 {
            return;
        }
        let (x, y) = self.turned(dx, dy);
        let (x, y) = (x + 98 - sprite.frame.full_width as i32 / 2, 79 - y - sprite.frame.full_height as i32 / 2);
        if distance > 2500 {
            sprite.draw_masked(self.canvas, x, y, &self.art.map_back);
        } else {
            sprite.draw(self.canvas, x, y);
        }
    }

    /// Like a dot, but points the way if it is too far for the map.
    fn hint(&mut self, (dx, dy): (i32, i32)) {
        let distance = dx * dx + dy * dy;
        if distance <= 4225 || distance >= 90_000 {
            self.dot(&self.art.map_markers[1], (dx, dy));
            return;
        }
        let (x, y) = self.turned(dx, dy);
        let angle = (x as f64).atan2(y as f64);
        let (x, y) = ((angle.sin() * 63.0) as i32, (angle.cos() * 57.0) as i32);
        self.art.map_edge.draw_rotated(self.canvas, [x + 88, 63 - y, 20, 20], (15, 15), angle, 256, None);
    }
}

#[allow(clippy::too_many_arguments)]
/// Draws the minimap. `image` is the map of the build area, with icons at the tiles in `functions`.
pub(crate) fn minimap(canvas: &mut Canvas, art: &Art, game: &Game, config: &lc_cache::config::Configs, cycle: i64, yaw: i32, (angle, zoom): (i32, i32), image: &Sprite, functions: &[(u8, u8, u8)]) {
    let compass = |canvas: &mut Canvas| art.compass.draw_rotated(canvas, [0, 0, 33, 33], (25, 25), radians(yaw), 256, Some(&art.compass_rows));
    let turned = (yaw + angle) & 0x7ff;
    canvas.clear();
    art.map_back.draw(canvas, 0, 0);
    if game.minimap_state == 2 {
        compass(canvas);
        return;
    }
    let (px, pz) = game.me.entity.motion().fine;
    let (bx, bz) = game.base;
    let (mx, mz) = ((px - bx * 128) / 32, (pz - bz * 128) / 32);
    let rows = Some(&art.map_rows[..]);
    image.draw_rotated(canvas, [25, 5, 146, 151], (mx + MAP_MARGIN, 464 - mz), radians(turned), zoom + 256, rows);
    compass(canvas);

    let mut dots = Dots { canvas, art, turn: (sin(turned) * 256 / (zoom + 256), cos(turned) * 256 / (zoom + 256)) };
    let tile = |x: i32, z: i32| (x * 4 + 2 - mx, z * 4 + 2 - mz);
    let fine = |(x, z): (i32, i32)| ((x - bx * 128) / 32 - mx, (z - bz * 128) / 32 - mz);
    for &(function, x, z) in functions {
        if let Some(sprite) = art.map_functions.get(function as usize) {
            dots.dot(sprite, tile(x as i32, z as i32));
        }
    }
    let [item_dot, npc_dot, player_dot, friend_dot] = &art.map_dots;
    let mut last = None;
    for item in game.ground_items.iter().filter(|i| i.level == game.level) {
        // Stacks on one tile make one dot.
        if last != Some((item.x, item.z)) {
            dots.dot(item_dot, tile(item.x - bx, item.z - bz));
        }
        last = Some((item.x, item.z));
    }
    for npc in &game.npcs {
        if config.npcs.get(npc.kind as usize).is_some_and(|k| k.minimap) {
            dots.dot(npc_dot, fine(npc.entity.motion().fine));
        }
    }
    let team = game.me.appearance.as_ref().map_or(0, |a| a.team);
    for player in &game.players {
        let Some(a) = &player.appearance else { continue };
        let friend = match (team, a.team) {
            (0, _) | (_, 0) => game.friends.iter().any(|f| f.world != 0 && f.name == a.name),
            (own, other) => own == other,
        };
        dots.dot(if friend { friend_dot } else { player_dot }, fine(player.entity.motion().fine));
    }
    if blink(cycle) {
        let at = match game.hint {
            Some(Hint::Npc(i)) => game.npc(i).map(|n| fine(n.entity.motion().fine)),
            Some(Hint::Player(i)) => game.player(i).map(|p| fine(p.entity.motion().fine)),
            Some(Hint::Tile { x, z, .. }) => Some(tile(x - bx, z - bz)),
            None => None,
        };
        if let Some(at) = at {
            dots.hint(at);
        }
    }
    if let Some((x, z)) = game.destination {
        dots.dot(&art.map_markers[0], tile(x - bx, z - bz));
    }
    canvas.fill_rect(97, 78, 3, 3, 0xffffff);
}
