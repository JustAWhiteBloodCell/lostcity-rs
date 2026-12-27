//! Notices random events, which want something of the player or are out to harm them. What to do about
//! each is in `events.lua`. This looks at every tick, so that scripts need not even wake up.

use lc_client::{Game, Target};
use mlua::{Lua, Result, Variadic};
use std::collections::VecDeque;

/// Items of random events, by revision 289.
const BOX: u16 = 3062;
const LAMP: u16 = 2528;
const HANDLES: [u16; 2] = [466, 492];
/// Map squares that random events take one to.
const MIME: (i32, i32) = (31, 74);
const MAZE: (i32, i32) = (45, 71);

/// What is going on: its name, and the number of an NPC or slot or the tile that it is about.
pub type Trouble = (&'static str, i64);

#[derive(Default)]
pub struct Watch {
    pub off: bool,
    /// What to leave alone until some tick.
    ignored: VecDeque<(String, i64, u64)>,
    tick: u64,
    /// The latest answer.
    pub now: Option<Trouble>,
}

fn tile((x, z): (i32, i32)) -> i64 {
    (x as i64) << 16 | z as i64
}

/// Everything that is going on, the most pressing first.
fn troubles(game: &Game, found: &mut dyn FnMut(u8, Trouble)) {
    let me = &game.me.entity;
    let (x, z) = me.tile();
    let far = |(tx, tz): (i32, i32)| (tx - x).abs().max((tz - z).abs());
    match (x >> 6, z >> 6) {
        MIME => found(1, ("mime", 0)),
        MAZE => found(1, ("maze", 0)),
        _ => {}
    }
    for npc in &game.npcs {
        let after_me = npc.entity.facing == Some(Target::Player(game.pid));
        let i_use = me.facing == Some(Target::Npc(npc.index));
        let (rank, name) = match npc.kind {
            391..=396 | 408 | 411 | 413..=436 | 438..=443 if after_me => (0, "guardian"),
            444..=452 if i_use => (2, "ent"),
            403..=406 if i_use => (2, "whirlpool"),
            390 if i_use => (2, "big fish"),
            409 if after_me => (3, "genie"),
            410 if after_me => (3, "old man"),
            956 if after_me => (3, "dwarf"),
            407 if far(npc.entity.tile()) <= 3 => (4, "plant"),
            _ => continue,
        };
        found(rank, (name, npc.index.into()));
    }
    for change in game.loc_changes.iter().filter(|c| c.level == game.level && far((c.x, c.z)) <= 1 && c.is_applied()) {
        match game.loc_at(change.level, change.x, change.z, change.layer).map(|l| l.id) {
            Some(2119..=2140) => found(2, ("gas rock", tile((change.x, change.z)))),
            Some(2141) => found(1, ("gas chest", tile((change.x, change.z)))),
            _ => {}
        }
    }
    let held = |component| (0..).zip(game.ui.inventory(component)).filter_map(|(slot, item)| Some((slot, item.as_ref()?.id)));
    for (slot, id) in held(crate::native::BACKPACK) {
        match id {
            BOX => found(5, ("box", 0)),
            LAMP => found(6, ("lamp", 0)),
            _ if HANDLES.contains(&id) => found(2, ("lost head", slot)),
            _ => {}
        }
    }
    if let Some((_, id)) = held(crate::native::WORN).find(|(_, id)| HANDLES.contains(id)) {
        found(2, ("lost head", -(id as i64)));
    }
}

impl Watch {
    /// Looks for something to see to.
    pub fn look(&mut self, game: &Game, tick: u64) -> bool {
        self.tick = tick;
        self.ignored.retain(|&(_, _, until)| until > tick);
        let mut best: Option<(u8, Trouble)> = None;
        if !self.off && game.scene.is_some() {
            troubles(game, &mut |rank, trouble| {
                let known = || self.ignored.iter().any(|(name, about, _)| name == trouble.0 && *about == trouble.1);
                if best.is_none_or(|(b, _)| rank < b) && !known() {
                    best = Some((rank, trouble));
                }
            });
        }
        self.now = best.map(|(_, trouble)| trouble);
        self.now.is_some()
    }

    pub fn ignore(&mut self, name: String, about: i64, ticks: u64) {
        self.ignored.retain(|(n, a, _)| (n, *a) != (&name, about));
        if self.ignored.len() == 64 {
            self.ignored.pop_front();
        }
        self.ignored.push_back((name, about, self.tick.saturating_add(ticks)));
    }
}

/// The way out: the nearest tile, by steps, that is at least so far from another, or else the furthest.
/// Returns that and how far it is from there.
pub fn refuge(_: &Lua, s: &mut lc_client::Session, (x, z, far): (i32, i32, i32)) -> Result<Variadic<i32>> {
    use lc_cache::SIZE;
    const OFFSETS: [(i32, i32); 8] = [(-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0)];
    let game = s.game();
    let map = game.collision[game.level as usize & 3].steps();
    let (mx, mz) = game.me.entity.tile();
    let (from, inside) = ((mx - game.base.0, mz - game.base.1), |v: i32| (1..SIZE as i32 - 1).contains(&v));
    if !inside(from.0) || !inside(from.1) {
        return Ok(Variadic::new());
    }
    let (ex, ez) = (x - game.base.0, z - game.base.1);
    let (mut seen, mut queue, mut best) = (vec![false; SIZE * SIZE], VecDeque::from([from]), (-1, from));
    seen[from.0 as usize * SIZE + from.1 as usize] = true;
    while let Some((x, z)) = queue.pop_front() {
        let away = (x - ex).abs().max((z - ez).abs());
        if away > best.0 {
            best = (away, (x, z));
        }
        if away >= far {
            break;
        }
        // Straight steps first, as walks take them.
        for dir in [1, 3, 5, 7, 0, 2, 4, 6] {
            let (nx, nz) = (x + OFFSETS[dir].0, z + OFFSETS[dir].1);
            if inside(nx) && inside(nz) && map.can(x as usize, z as usize, dir) && !std::mem::replace(&mut seen[nx as usize * SIZE + nz as usize], true) {
                queue.push_back((nx, nz));
            }
        }
    }
    let (away, (x, z)) = best;
    Ok([x + game.base.0, z + game.base.1, away].into_iter().collect())
}
