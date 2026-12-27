//! Following a way across the world, through the doors on it. What is done here is what has to look at
//! many tiles; the jobs in Lua decide and wait.

use lc_cache::{Layer, Route, SIZE, Tile, beyond_wall, opens};
use lc_client::{Game, Session};
use mlua::{Error, Lua, Result, Value, Variadic};

/// Tiles to look ahead. The server sends new surroundings long before the end of them.
const AHEAD: usize = 60;
/// Doors closer than this are opened at once, which walks up to them too.
const CLOSE: usize = 20;

/// The way that a bot is on, and doors that it could not open.
#[derive(Default)]
pub(crate) struct Journey {
    route: Option<(u8, Route)>,
    /// Place on the way.
    at: usize,
    /// Until which tick to stay away from a door.
    closed: Vec<(Tile, u64)>,
}

fn journey(lua: &Lua) -> Result<mlua::AppDataRefMut<'_, Journey>> {
    lua.app_data_mut().ok_or_else(|| Error::runtime("already on the way"))
}

fn here(game: &Game) -> Tile {
    let (x, z) = game.me.entity.tile();
    (game.level, x, z)
}

fn plan(lua: &Lua, s: &Session, (x, z, reach, now): (i32, i32, i32, u64)) -> Result<std::result::Result<Route, &'static str>> {
    let mut journey = journey(lua)?;
    journey.closed.retain(|&(_, until)| until > now);
    let closed: Vec<_> = journey.closed.iter().map(|&(door, _)| door).collect();
    let Some(world) = s.assets().world() else { return Ok(Err("loading")) };
    let from = here(s.game());
    Ok(world.route(from, (from.0, x, z), reach.clamp(0, SIZE as i32), &closed).ok_or("cant_reach"))
}

/// Finds a way to a tile, or to the nearest within some distance, and gets ready to follow it. Returns
/// how that went, the number of steps, and where it ends.
pub fn depart(lua: &Lua, s: &mut Session, to: (i32, i32, i32, u64)) -> Result<(&'static str, usize, i32, i32)> {
    let route = match plan(lua, s, to)? {
        Ok(route) => route,
        Err(why) => return Ok((why, 0, 0, 0)),
    };
    let (steps, end) = (route.tiles.len() - 1, route.tiles.last().copied().unwrap_or_default());
    let mut journey = journey(lua)?;
    (journey.route, journey.at) = (Some((s.game().level, route)), 0);
    Ok(("ok", steps, end.0.into(), end.1.into()))
}

/// Finds a way too, but only to tell its corners.
pub fn path(lua: &Lua, s: &mut Session, to: (i32, i32, i32, u64)) -> Result<(Option<Vec<i32>>, Option<&'static str>)> {
    let route = match plan(lua, s, to)? {
        Ok(route) => route.tiles,
        Err(why) => return Ok((None, Some(why))),
    };
    let step = |i: usize| (route[i].0 as i32 - route[i - 1].0 as i32, route[i].1 as i32 - route[i - 1].1 as i32);
    let corners = (0..route.len()).filter(|&i| i + 1 == route.len() || i > 0 && step(i) != step(i + 1));
    Ok((Some(corners.flat_map(|i| [route[i].0.into(), route[i].1.into()]).collect()), None))
}

/// The direction of a step, clockwise from north-west.
fn direction((ax, az): (i32, i32), (bx, bz): (i32, i32)) -> usize {
    match (bx - ax, bz - az) {
        (-1, 1) => 0,
        (0, 1) => 1,
        (1, 1) => 2,
        (1, 0) => 3,
        (1, -1) => 4,
        (0, -1) => 5,
        (-1, -1) => 6,
        _ => 7,
    }
}

/// The closed door that is in the way of a step, as its tile, id and the number of the option to use.
fn door(s: &Session, (ax, az): (i32, i32), (bx, bz): (i32, i32)) -> Option<[i64; 4]> {
    let (game, config) = (s.game(), &s.assets().config);
    // Doors are on either tile, or on one next to both when the step is diagonal.
    let tiles = [(bx, bz), (ax, az), (ax, bz), (bx, az)];
    let locs = tiles.into_iter().flat_map(|(x, z)| [Layer::Wall, Layer::Ground].map(|layer| game.loc_at(game.level, x, z, layer)));
    let doors = || locs.clone().flatten().filter_map(|l| {
        let kind = game.resolve_loc(l.id, config).filter(|k| opens(l.id, k, l.shape))?;
        let op = kind.op.iter().position(|o| o.as_deref().is_some_and(|o| o.eq_ignore_ascii_case("open")))?;
        Some((l, [l.x.into(), l.z.into(), l.id.into(), op as i64 + 1]))
    });
    // Both tiles may have one, of which the other leads elsewhere.
    let between = |x: i32, z: i32, angle: u8| {
        let (dx, dz) = beyond_wall(angle);
        let other = (x + dx, z + dz);
        ((x, z), other) == ((ax, az), (bx, bz)) || ((x, z), other) == ((bx, bz), (ax, az))
    };
    doors().find(|(l, _)| l.shape == 0 && between(l.x, l.z, l.angle)).or_else(|| doors().next()).map(|(_, door)| door)
}

/// Goes on along the way. Returns "walk" and the number of steps it takes until there is more to do,
/// "door" with its tile, id and option, "there", "wait" while the surroundings load, or "lost" when
/// another way has to be found.
pub fn follow(lua: &Lua, s: &mut Session, run: bool) -> Result<(&'static str, Variadic<i64>)> {
    let said = |what: &'static str| Ok((what, Variadic::new()));
    let mut journey = journey(lua)?;
    let Journey { route, at, .. } = &mut *journey;
    let game = s.game();
    if game.scene.is_none() {
        return said("wait");
    }
    let (level, me) = (game.level, game.me.entity.tile());
    let Some((_, route)) = route.as_ref().filter(|(l, _)| *l == level) else { return said("lost") };
    let tile = |i: usize| (route.tiles[i].0 as i32, route.tiles[i].1 as i32);
    let last = route.tiles.len() - 1;
    let end = last.min(*at + AHEAD);
    // The walk is only roughly the way, so the nearest tile of it counts. The furthest of equals, as
    // it may come back past here.
    let far = |i: usize| (tile(i).0 - me.0).abs().max((tile(i).1 - me.1).abs());
    let Some(now) = (*at..=end).rev().min_by_key(|&i| far(i)).filter(|&i| far(i) <= 5) else { return said("lost") };
    *at = now;
    if me == tile(last) {
        return said("there");
    }
    let map = &game.collision[level as usize & 3];
    let inside = |i: usize| game.to_local(tile(i).0, tile(i).1).filter(|(x, z)| (1..=102).contains(x) && (1..=102).contains(z));
    let open = |i: usize| inside(i).filter(|_| inside(i + 1).is_some()).map(|(x, z)| map.steps().can(x as usize, z as usize, direction(tile(i), tile(i + 1))));
    let end = last.min(now + AHEAD);
    let stop = (now..end).find(|&i| open(i) != Some(true)).unwrap_or(end);
    let shut = stop < end && open(stop) == Some(false);
    if shut && stop - now <= CLOSE && let Some(door) = door(s, tile(stop), tile(stop + 1)) {
        return Ok(("door", door.into_iter().collect()));
    }
    // Something that is no door has to be walked around.
    let survey = crate::native::Surveyor::of(lua, game);
    let beyond = (stop + 1..=end).rev().filter(|_| shut && stop - now <= 2).find(|&i| survey.reaches(tile(i), lc_client::Goal::Tile));
    let to = beyond.unwrap_or(stop);
    // Being next to the way may mean to be on the other side of a wall.
    let (x, z) = tile(to);
    if (x, z) == me || !survey.reaches((x, z), lc_client::Goal::Tile) || !s.walk_to(x, z, run) {
        return said("lost");
    }
    Ok(("walk", [(to - now).max(far(now) as usize) as i64].into_iter().collect()))
}

/// Remembers that a door does not open.
pub fn avoid(lua: &Lua, s: &mut Session, (x, z, until): (i32, i32, u64)) -> Result<Value> {
    journey(lua)?.closed.push(((s.game().level, x, z), until));
    Ok(Value::Nil)
}

/// Whether a door on this level is left alone at some tick.
pub fn avoided(lua: &Lua, s: &mut Session, (x, z, now): (i32, i32, u64)) -> Result<bool> {
    let door = (s.game().level, x, z);
    Ok(journey(lua)?.closed.iter().any(|&(d, until)| d == door && until > now))
}
