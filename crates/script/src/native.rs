//! What scripts are given to see and do, in its simplest form. The prelude makes the rest from it.

use crate::{
    Data, Kind, Pattern, SESSION, Shared,
    bus::{Bus, Inbox},
    index::{Choice, Query, is_shown},
    journey,
};
use lc_cache::{CollisionMap, config::ObjType};
use lc_client::{Entity, Game, Goal, Item, ModelRef, Reach, Session, Target, Verb};
use mlua::{AnyUserData, Error, FromLua, FromLuaMulti, IntoLuaMulti, Lua, MultiValue, Result, Table, Value, Variadic};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// Components of the backpack and of what is worn.
pub const BACKPACK: u16 = 3214;
pub const WORN: u16 = 1688;

pub const SKILLS: [&str; 21] = [
    "Attack", "Defence", "Strength", "Hitpoints", "Ranged", "Prayer", "Magic", "Cooking", "Woodcutting", "Fletching", "Fishing",
    "Firemaking", "Crafting", "Smithing", "Mining", "Herblore", "Agility", "Thieving", "Slayer", "Farming", "Runecraft",
];

pub(crate) fn with<R>(lua: &Lua, act: impl FnOnce(&mut Session) -> Result<R>) -> Result<R> {
    lua.named_registry_value::<AnyUserData>(SESSION)?.borrow_mut_scoped(act)?
}

/// The searches of a bot. The prelude knows them by their place here.
#[derive(Default)]
struct Queries(Vec<(Query, Option<Kept>)>);

/// The last answer to a search for locs. They hardly ever change, so it often still holds.
#[derive(Clone)]
struct Kept {
    survey: Rc<Surveyor>,
    revision: u64,
    must_reach: bool,
    best: Option<Row>,
}

type Name = (Option<String>, bool);

fn pattern((text, exact_case): Name) -> Option<Pattern> {
    text.map(|text| Pattern { text, exact_case, literal: false })
}

fn query(lua: &Lua, s: &mut Session, (kind, name, case, option, option_case): (String, Option<String>, bool, Value, bool)) -> Result<usize> {
    let kind = match kind.as_str() {
        "locs" => Kind::Loc,
        "npcs" => Kind::Npc,
        _ => Kind::Obj,
    };
    let option = match option {
        Value::Nil => Choice::Any,
        Value::Integer(n) => Choice::Number(usize::try_from(n).unwrap_or(0)),
        text => pattern((Some(String::from_lua(text, lua)?), option_case)).map_or(Choice::Any, Choice::Named),
    };
    let query = shared(lua)?.query(&s.assets().config, kind, pattern((name, case)), &option).map_err(Error::runtime)?;
    let mut queries = lua.app_data_mut::<Queries>().ok_or_else(|| Error::runtime("no searches"))?;
    queries.0.push((query, None));
    Ok(queries.0.len() - 1)
}

fn known(lua: &Lua, query: usize) -> Result<Query> {
    lua.app_data_ref::<Queries>().and_then(|q| q.0.get(query).map(|q| q.0.clone())).ok_or_else(|| Error::runtime("no such search"))
}

/// What to do to a target: which kind of thing, and its number.
struct Doing(String, u16);

impl FromLua for Doing {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        let table = Table::from_lua(value, lua)?;
        Ok(Doing(table.get(1)?, table.get(2)?))
    }
}

fn shared(lua: &Lua) -> Result<Rc<Shared>> {
    lua.app_data_ref::<Rc<Shared>>().map(|s| s.clone()).ok_or_else(|| Error::runtime("no indexes"))
}

/// Options that a type offers, with the numbers they are used by.
fn options(lua: &Lua, ops: &[Option<Box<str>>]) -> Result<Table> {
    let list = lua.create_table()?;
    for (op, i) in ops.iter().zip(1..) {
        if let Some(text) = op.as_deref().filter(|t| is_shown(t)) {
            let option = lua.create_table()?;
            option.set("text", text)?;
            option.set("opIndex", i)?;
            list.push(option)?;
        }
    }
    Ok(list)
}

/// Makes room for what a bot remembers. All of it at the start, as mlua takes nothing new while anything
/// it has is in use.
pub fn remember(lua: &Lua, shared: &Rc<Shared>) {
    lua.set_app_data(shared.clone());
    lua.set_app_data(Queries::default());
    lua.set_app_data(Survey(RefCell::default()));
    lua.set_app_data(crate::journey::Journey::default());
}

/// Tells how far things are and whether there is a way to them.
pub(crate) struct Surveyor {
    base: (i32, i32),
    level: u8,
    me: (i32, i32),
    /// Holding on to this makes any change to it go to a copy.
    map: Arc<CollisionMap>,
    reach: OnceCell<Reach>,
}

/// The last one of a bot.
struct Survey(RefCell<Option<Rc<Surveyor>>>);

impl Surveyor {
    /// One that was made earlier will do as long as the player and the map stay as they are.
    pub(crate) fn of(lua: &Lua, game: &Game) -> Rc<Self> {
        let (me, map) = (game.me.entity.tile(), &game.collision[game.level as usize & 3]);
        let make = || Rc::new(Surveyor { base: game.base, level: game.level, me, map: map.clone(), reach: OnceCell::new() });
        let Some(last) = lua.app_data_ref::<Survey>() else { return make() };
        let mut last = last.0.borrow_mut();
        match &*last {
            Some(s) if (s.me, s.base, s.level) == (me, game.base, game.level) && Arc::ptr_eq(&s.map, map) => s.clone(),
            _ => last.insert(make()).clone(),
        }
    }

    fn distance(&self, (x, z): (i32, i32)) -> i32 {
        (x - self.me.0).abs().max((z - self.me.1).abs())
    }

    pub(crate) fn reaches(&self, (x, z): (i32, i32), goal: Goal) -> bool {
        let reach = self.reach.get_or_init(|| Reach::new(&self.map, (self.me.0 - self.base.0, self.me.1 - self.base.1)));
        reach.reaches(&self.map, (x - self.base.0, z - self.base.1), goal)
    }
}

/// What the prelude makes a table of: an id, a tile, the distance, whether it can be reached, and what
/// else there is to know about such things. Numbers get into Lua much faster than anything else.
type Row = [i64; 12];

struct Found<'a> {
    id: u16,
    name: &'a str,
    tile: (i32, i32),
    goal: Goal,
    more: [i64; 7],
}

enum Answer {
    Best(Option<Row>),
    All(Vec<Row>),
}

impl IntoLuaMulti for Answer {
    fn into_lua_multi(self, lua: &Lua) -> Result<MultiValue> {
        match self {
            Answer::Best(Some(row)) => Ok(row.into_iter().map(Value::Integer).collect()),
            Answer::All(rows) if !rows.is_empty() => lua.create_sequence_from(rows.into_iter().flatten())?.into_lua_multi(lua),
            _ => Ok(MultiValue::new()),
        }
    }
}

/// Answers with everything, nearest first. Or, given whether it has to be reachable, just the best:
/// with the shortest name, then one that can be reached, then the nearest.
fn answer<'a>(survey: &Surveyor, found: impl Iterator<Item = Found<'a>>, best: Option<bool>) -> Answer {
    let row = |f: &Found, reachable: bool| {
        let [a, b, c, d, e, g, h] = f.more;
        [f.id.into(), f.tile.0.into(), f.tile.1.into(), survey.distance(f.tile).into(), reachable.into(), a, b, c, d, e, g, h]
    };
    let Some(must_reach) = best else {
        let mut all: Vec<_> = found.collect();
        all.sort_by_key(|f| (survey.distance(f.tile), f.tile));
        return Answer::All(all.iter().map(|f| row(f, survey.reaches(f.tile, f.goal))).collect());
    };
    // Only what beats the best so far is worth a look at whether it can be reached.
    let (mut near, mut any) = (None, None);
    for f in found {
        let rank = (f.name.chars().count(), survey.distance(f.tile), f.tile);
        let beats = |best: &Option<(_, Found)>| best.as_ref().is_none_or(|(b, _)| rank < *b);
        if beats(&near) && survey.reaches(f.tile, f.goal) {
            near = Some((rank, f));
        } else if near.is_none() && beats(&any) {
            any = Some((rank, f));
        }
    }
    let reachable = near.is_some();
    Answer::Best(near.or(any.filter(|_| !must_reach)).map(|(_, f)| row(&f, reachable)))
}

/// Looks for what a query names, and if there is nothing for what it literally names.
fn seek(query: &Query, look: impl Fn(&[u16]) -> Answer) -> Answer {
    let found = look(&query.ids);
    match &query.literal {
        Some(ids) if matches!(&found, Answer::Best(None)) || matches!(&found, Answer::All(l) if l.is_empty()) => look(ids),
        _ => found,
    }
}

/// A search by its number, and what [`answer`] needs to know.
type Search = (usize, Option<bool>);

const NEXT_TO: Goal = Goal::Beside { width: 1, length: 1, blocked_sides: 0 };

/// Hitpoints, those at full health, ticks since it was hit (-1 for never), animation and effect.
fn condition(e: &Entity, now: i64) -> [i64; 5] {
    let hit = if e.combat_until == 0 { -1 } else { (now + 300 - e.combat_until).max(0) / 30 };
    [e.health.into(), e.total_health.into(), hit, e.anim.into(), e.spotanim.as_ref().map_or(-1, |s| s.id.into())]
}

/// Someone as one number: from 1 for NPCs, from -1 down for players, 0 for nobody.
fn number(target: Option<Target>) -> i64 {
    match target {
        None => 0,
        Some(Target::Npc(index)) => index as i64 + 1,
        Some(Target::Player(index)) => -(index as i64) - 1,
    }
}

fn npcs(lua: &Lua, s: &mut Session, (query, best): Search) -> Result<Answer> {
    let (game, config, now) = (s.game(), &s.assets().config, s.cycle());
    let survey = Surveyor::of(lua, game);
    Ok(seek(&known(lua, query)?, |ids| {
        // Some look like others, depending on a variable.
        let shown = game.npcs.iter().filter_map(|n| Some((n, config.shown_npc(n.kind, &game.varps)?)));
        let found = shown.filter(|(_, kind)| ids.binary_search(kind).is_ok()).filter_map(|(npc, kind)| {
            let [hp, max, fights, anim, spot] = condition(&npc.entity, now);
            let name = config.npcs.get(kind as usize)?.name.as_deref()?;
            Some(Found { id: kind, name, tile: npc.entity.tile(), goal: NEXT_TO, more: [npc.index.into(), hp, max, fights, anim, spot, number(npc.entity.facing)] })
        });
        answer(&survey, found, best)
    }))
}

/// Their names come separately, in the same order.
fn players(lua: &Lua, s: &mut Session, (): ()) -> Result<(Vec<i64>, Vec<String>)> {
    let (game, now) = (s.game(), s.cycle());
    let survey = Surveyor::of(lua, game);
    let found = game.players.iter().filter_map(|p| {
        let ([hp, max, fights, anim, spot], looks) = (condition(&p.entity, now), p.appearance.as_deref()?);
        // An object is worn from 512 on. The weapon is in the fourth place.
        let shown = looks.headicons as i64 | (looks.worn[3].saturating_sub(511) as i64) << 8 | (number(p.entity.facing) + 0x10000) << 24;
        let more = [hp, max, fights, anim, spot, looks.combat_level.into(), shown];
        Some(Found { id: p.index, name: &looks.name, tile: p.entity.tile(), goal: NEXT_TO, more })
    });
    let Answer::All(rows) = answer(&survey, found, None) else { return Ok(Default::default()) };
    let name = |row: &Row| game.player(row[0] as u16).map_or(String::new(), |p| p.name().to_owned());
    let names = rows.iter().map(name).collect();
    Ok((rows.into_iter().flatten().collect(), names))
}

fn locs(lua: &Lua, s: &mut Session, (query, best): Search) -> Result<Answer> {
    let (game, config, shared) = (s.game(), &s.assets().config, shared(lua)?);
    let survey = Surveyor::of(lua, game);
    let kept = lua.app_data_ref::<Queries>().and_then(|q| q.0.get(query)?.1.clone());
    if let (Some(kept), Some(must_reach)) = (kept, best)
        && (kept.revision, kept.must_reach) == (game.loc_revision, must_reach)
        && Rc::ptr_eq(&kept.survey, &survey)
    {
        return Ok(Answer::Best(kept.best));
    }
    let found = seek(&known(lua, query)?, |ids| {
        let found = shared.find_locs(game, config, ids).into_iter().filter_map(|(loc, shown)| {
            let (own, kind) = (config.locs.get(loc.id as usize)?, config.locs.get(shown as usize)?);
            let more = [loc.level.into(), loc.shape.into(), loc.angle.into(), shown.into(), 0, 0, 0];
            Some(Found { id: loc.id, name: kind.name.as_deref()?, tile: (loc.x, loc.z), goal: Goal::of_loc(own, loc.shape, loc.angle), more })
        });
        answer(&survey, found, best)
    });
    if let (Answer::Best(best), Some(must_reach)) = (&found, best)
        && let Some(mut queries) = lua.app_data_mut::<Queries>()
        && let Some((_, kept)) = queries.0.get_mut(query)
    {
        *kept = Some(Kept { survey, revision: game.loc_revision, must_reach, best: *best });
    }
    Ok(found)
}

fn ground_items(lua: &Lua, s: &mut Session, (query, best): Search) -> Result<Answer> {
    let (game, config) = (s.game(), &s.assets().config);
    let survey = Surveyor::of(lua, game);
    Ok(seek(&known(lua, query)?, |ids| {
        let here = game.ground_items.iter().filter(|i| i.level == game.level && ids.binary_search(&i.id).is_ok());
        let found = here.filter_map(|item| {
            let name = config.objs.get(item.id as usize)?.name.as_deref()?;
            Some(Found { id: item.id, name, tile: (item.x, item.z), goal: Goal::Tile, more: [item.count.into(), 0, 0, 0, 0, 0, 0] })
        });
        answer(&survey, found, best)
    }))
}

/// What all things of a type have in common: name, options, combat level and size.
fn kind(lua: &Lua, s: &mut Session, (what, id): (String, usize)) -> Result<(Option<String>, Table, i32, i32)> {
    let config = &s.assets().config;
    let (name, ops, level, size): (_, &[_], _, _) = match what.as_str() {
        "npcs" => config.npcs.get(id).map(|k| (&k.name, &k.op[..], k.vislevel.max(0), k.size)),
        "locs" => config.locs.get(id).map(|k| (&k.name, &k.op[..], 0, 0)),
        "held" => config.objs.get(id).map(|k| (&k.name, &k.iop[..], 0, 0)),
        _ => config.objs.get(id).map(|k| (&k.name, &k.op[..], 0, 0)),
    }.ok_or_else(|| Error::runtime("no such type"))?;
    Ok((name.as_deref().map(str::to_owned), options(lua, ops)?, level, size))
}

/// Items in a component, with their slots and types.
fn held(s: &Session, component: u16) -> impl Iterator<Item = (usize, Item, &ObjType)> {
    let slots = s.game().ui.inventory(component).iter().enumerate();
    slots.filter_map(|(slot, item)| Some((slot, (*item)?, s.assets().config.objs.get(item.as_ref()?.id as usize)?)))
}

/// Slots, ids and counts, one after the other.
fn items(_: &Lua, s: &mut Session, component: u16) -> Result<Vec<i64>> {
    Ok(held(s, component).flat_map(|(slot, item, _)| [slot as i64, item.id.into(), item.count.into()]).collect())
}

/// Items that a query names, and if there are none those that it literally names.
fn chosen<'a>(lua: &Lua, s: &'a Session, component: u16, query: usize) -> Result<impl Iterator<Item = (usize, Item, &'a ObjType)>> {
    let Query { ids, literal } = known(lua, query)?;
    let any = |ids: &[u16]| held(s, component).any(|(_, item, _)| ids.binary_search(&item.id).is_ok());
    let ids = literal.filter(|_| !any(&ids)).unwrap_or(ids);
    Ok(held(s, component).filter(move |(_, item, _)| ids.binary_search(&item.id).is_ok()))
}

/// The one with the shortest name.
fn item(lua: &Lua, s: &mut Session, (component, query): (u16, usize)) -> Result<Option<Vec<i64>>> {
    let best = chosen(lua, s, component, query)?.min_by_key(|(_, _, kind)| kind.name.as_deref().map(|n| n.chars().count()));
    Ok(best.map(|(slot, item, _)| vec![slot as i64, item.id.into(), item.count.into()]))
}

fn tally(lua: &Lua, s: &mut Session, (component, query): (u16, usize)) -> Result<i64> {
    Ok(chosen(lua, s, component, query)?.map(|(_, item, _)| item.count as i64).sum())
}

fn player(_: &Lua, s: &mut Session, (): ()) -> Result<Variadic<i64>> {
    let (game, health) = (s.game(), s.game().stats[3]);
    let ((x, z), [now, max, fights, anim, spot]) = (game.me.entity.tile(), condition(&game.me.entity, s.cycle()));
    let level = game.me.appearance.as_ref().map_or(0, |a| a.combat_level);
    let values = [x.into(), z.into(), game.level.into(), health.level.into(), health.base.into(), now, max, fights, anim, spot];
    let rest = [game.run_energy.into(), game.run_weight.into(), game.destination.is_some().into(), level.into(), number(game.me.entity.facing)];
    Ok(values.into_iter().chain(rest).collect())
}

/// Deaths, respawns, the ticks since the last death, how often the server stopped a walk and refused
/// something and the ticks since then, and the icons above the head.
fn record(_: &Lua, s: &mut Session, (): ()) -> Result<Variadic<Option<i64>>> {
    let (game, r) = (s.game(), &s.game().record);
    let ago = |tick: Option<u64>| tick.map(|t| (r.ticks - t) as i64);
    let icons = game.me.appearance.as_ref().map_or(0, |a| a.headicons);
    let numbers = [Some(r.deaths.into()), Some(r.respawns.into()), ago(r.died), Some(r.stops.0.into()), ago(r.stops.1), Some(r.refusals.0.into()), ago(r.refusals.1), Some(icons.into())];
    Ok(numbers.into_iter().collect())
}

/// Hits, five numbers each: ticks ago, from whom, to whom, damage, and the health left. They are kept
/// from the first time that someone asks.
fn blows(_: &Lua, s: &mut Session, (): ()) -> Result<Vec<i64>> {
    let r = s.record_mut();
    let now = r.ticks;
    let blows = r.blows.get_or_insert_default();
    Ok(blows.iter().flat_map(|b| [(now - b.tick) as i64, number(b.from), number(b.to), b.damage.into(), b.health.into()]).collect())
}

/// The button of the combat tab for a style of fighting: it sets the variable for that.
fn style_button(_: &Lua, s: &mut Session, style: u16) -> Result<Option<u16>> {
    const STYLE: u16 = 43;
    let Some(tab) = s.game().ui.tabs[0] else { return Ok(None) };
    let sets = |id: u16| s.assets().interfaces.get(id).is_some_and(|c| c.button_varp() == Some(STYLE) && c.conditions.first().is_some_and(|c| c.operand == style));
    Ok(s.buttons(tab).into_iter().map(|(id, _)| id).find(|&id| sets(id)))
}

/// The buttons of an interface: pairs of component and text.
fn buttons(_: &Lua, s: &mut Session, root: u16) -> Result<Variadic<mlua::Either<u16, String>>> {
    Ok(s.buttons(root).into_iter().flat_map(|(id, text)| [mlua::Either::Left(id), mlua::Either::Right(text.to_owned())]).collect())
}

fn skills(lua: &Lua, s: &mut Session, (): ()) -> Result<Table> {
    let list = lua.create_table()?;
    for (name, stat) in SKILLS.into_iter().zip(&s.game().stats) {
        let table = lua.create_table()?;
        table.set("name", name)?;
        table.set("level", stat.level)?;
        table.set("baseLevel", stat.base)?;
        table.set("experience", stat.xp)?;
        list.push(table)?;
    }
    Ok(list)
}

/// Level, level without boosts and experience.
fn skill(_: &Lua, s: &mut Session, name: String) -> Result<(Option<i64>, Option<i64>, Option<i64>)> {
    let place = SKILLS.iter().position(|n| n.eq_ignore_ascii_case(&name));
    let stat = place.and_then(|i| s.game().stats.get(i));
    Ok((stat.map(|s| s.level.into()), stat.map(|s| s.base.into()), stat.map(|s| s.xp.into())))
}

/// What the dialogue says, and what can be answered.
fn dialog(lua: &Lua, s: &mut Session, (): ()) -> Result<Table> {
    use lc_cache::interface::Button;
    let (table, options) = (lua.create_table()?, lua.create_table()?);
    let mut lines = Vec::new();
    for (id, button, text) in s.dialogue() {
        if button == Button::None {
            lines.push(text);
            continue;
        }
        let option = lua.create_table()?;
        option.set("index", options.raw_len() + 1)?;
        option.set("text", text)?;
        option.set("componentId", id)?;
        options.push(option)?;
    }
    table.set("isOpen", s.game().ui.chat.is_some())?;
    table.set("isWaiting", s.game().ui.resumed)?;
    table.set("text", lines.join("\n"))?;
    table.set("options", options)?;
    Ok(table)
}

/// Every component of the dialogue with text.
fn pages(lua: &Lua, s: &mut Session, (): ()) -> Result<Table> {
    let list = lua.create_table()?;
    for (id, button, text) in s.dialogue() {
        let part = lua.create_table()?;
        part.set("id", id)?;
        part.set("text", text)?;
        part.set("isButton", button != lc_cache::interface::Button::None)?;
        list.push(part)?;
    }
    Ok(list)
}

/// Walks to the nearest tile within a distance of a goal that there is a way to. Returns whether there
/// is one, and whether the goal is in sight at all.
fn walk(lua: &Lua, s: &mut Session, (x, z, tolerance, run): (i32, i32, i32, bool)) -> Result<(bool, bool)> {
    let game = s.game();
    if game.scene.is_none() || game.to_local(x, z).is_none() {
        return Ok((false, false));
    }
    let survey = Surveyor::of(lua, game);
    let tolerance = tolerance.clamp(0, 103);
    let around = (x - tolerance..=x + tolerance).flat_map(|x| (z - tolerance..=z + tolerance).map(move |z| (x, z)));
    let near = around.filter(|&t| survey.reaches(t, Goal::Tile));
    let best = near.min_by_key(|&(tx, tz)| ((tx - x).abs().max((tz - z).abs()), survey.distance((tx, tz))));
    Ok((best.is_some_and(|(x, z)| s.walk_to(x, z, run)), true))
}

/// Something to do to a target: an option, a spell or an item from the backpack.
fn verb(s: &Session, Doing(kind, number): Doing) -> Option<Verb> {
    match kind.as_str() {
        "op" => Some(Verb::Op(u8::try_from(number).ok().filter(|n| (1..=5).contains(n))?)),
        "spell" => Some(Verb::Spell(number)),
        "item" => {
            let item = (*s.game().ui.inventory(BACKPACK).get(number as usize)?)?;
            Some(Verb::Item { id: item.id, slot: number, component: BACKPACK })
        }
        _ => None,
    }
}

/// Makes the table of functions.
pub fn functions(lua: &Lua, shared: &Rc<Shared>, bus: &Rc<Bus>, name: &str, inbox: Inbox) -> Result<Table> {
    let table = lua.create_table()?;
    fn add<A: FromLuaMulti, R: IntoLuaMulti>(lua: &Lua, table: &Table, name: &str, act: impl Fn(&Lua, &mut Session, A) -> Result<R> + 'static) -> Result<()> {
        table.set(name, lua.create_function(move |lua, args: A| with(lua, |s| act(lua, s, args)))?)
    }
    let t = &table;
    add(lua, t, "kind", kind)?;
    add(lua, t, "npcs", npcs)?;
    add(lua, t, "players", players)?;
    add(lua, t, "locs", locs)?;
    add(lua, t, "groundItems", ground_items)?;
    add(lua, t, "query", query)?;
    add(lua, t, "items", items)?;
    add(lua, t, "item", item)?;
    add(lua, t, "tally", tally)?;
    add(lua, t, "player", player)?;
    add(lua, t, "index", |_, s, (): ()| Ok(s.game().pid))?;
    add(lua, t, "display", |_, s, (): ()| Ok(s.game().me.name().to_owned()))?;
    add(lua, t, "moving", |_, s, (): ()| Ok(s.game().destination.is_some()))?;
    add(lua, t, "skills", skills)?;
    add(lua, t, "skill", skill)?;
    add(lua, t, "dialog", dialog)?;
    add(lua, t, "pages", pages)?;
    add(lua, t, "isTalking", |_, s, (): ()| Ok(s.game().ui.chat.is_some()))?;
    add(lua, t, "walk", walk)?;
    add(lua, t, "depart", journey::depart)?;
    add(lua, t, "follow", journey::follow)?;
    add(lua, t, "path", journey::path)?;
    add(lua, t, "avoid", journey::avoid)?;
    add(lua, t, "avoided", journey::avoided)?;
    add(lua, t, "record", record)?;
    add(lua, t, "blows", blows)?;
    add(lua, t, "buttons", buttons)?;
    add(lua, t, "styleButton", style_button)?;
    add(lua, t, "place", |_, s, tab: usize| Ok(s.game().ui.tabs.get(tab).copied().flatten()))?;
    add(lua, t, "chatModal", |_, s, (): ()| Ok(s.game().ui.chat))?;
    add(lua, t, "cost", |_, s, id: usize| Ok(s.assets().config.objs.get(id).map(|o| o.cost)))?;
    add(lua, t, "hasLoc", |_, s, (x, z, id): (i32, i32, u16)| Ok(s.game().find_loc(x, z, id).is_some()))?;
    add(lua, t, "useNpc", |_, s, (index, doing): (u16, Doing)| Ok(verb(s, doing).is_some_and(|v| s.game().npc(index).is_some() && { s.use_npc(index, v); true })))?;
    add(lua, t, "usePlayer", |_, s, (index, doing): (u16, Doing)| {
        Ok(verb(s, doing).is_some_and(|v| s.game().players.iter().any(|p| p.index == index) && { s.use_player(index, v); true }))
    })?;
    add(lua, t, "useLoc", |_, s, (x, z, id, doing): (i32, i32, u16, Doing)| {
        Ok(verb(s, doing).is_some_and(|v| s.game().find_loc(x, z, id).is_some() && { s.use_loc(x, z, id, v); true }))
    })?;
    add(lua, t, "useGroundItem", |_, s, (x, z, id, doing): (i32, i32, u16, Doing)| {
        let there = s.game().ground_items.iter().any(|i| (i.level, i.x, i.z, i.id) == (s.game().level, x, z, id));
        Ok(verb(s, doing).is_some_and(|v| there && { s.use_ground_item(x, z, id, v); true }))
    })?;
    add(lua, t, "useHeld", |_, s, (slot, doing): (u16, Doing)| Ok(verb(s, doing).is_some_and(|v| s.use_held(BACKPACK, slot, v))))?;
    add(lua, t, "invButton", |_, s, (component, slot, option): (u16, u16, u8)| Ok((1..=5).contains(&option) && s.inv_button(component, slot, option)))?;
    add(lua, t, "click", |_, s, component: u16| Ok(s.click(component)))?;
    add(lua, t, "resume", |_, s, (): ()| Ok(s.resume_chat()))?;
    add(lua, t, "close", |_, s, (): ()| { s.close_modal(); Ok(()) })?;
    add(lua, t, "count", |_, s, n: i32| Ok(s.game().ui.count_dialog && { s.enter_count(n); true }))?;
    add(lua, t, "tab", |_, s, tab: u8| Ok(tab < 14 && { s.select_tab(tab); true }))?;
    add(lua, t, "say", |_, s, text: String| { s.say(&text); Ok(()) })?;
    add(lua, t, "tell", |_, s, (name, text): (String, String)| { s.message_friend(&name, &text); Ok(()) })?;
    add(lua, t, "longest", |_, s, (): ()| Ok(s.longest_chat()))?;
    add(lua, t, "command", |_, s, text: String| { s.command(&text); Ok(()) })?;
    add(lua, t, "logout", |_, s, (): ()| Ok(s.logout()))?;
    add(lua, t, "design", |_, s, (female, seed): (bool, Option<u32>)| {
        let design = seed.map_or_else(|| s.default_design(female), |seed| s.random_design(female, seed));
        s.save_design(&design);
        Ok(())
    })?;
    add(lua, t, "hasTab", |_, s, tab: usize| Ok(s.game().ui.tabs.get(tab).is_some_and(Option::is_some)))?;
    add(lua, t, "text", |_, s, component: u16| Ok(s.text(component).map(str::to_owned)))?;
    add(lua, t, "refuge", crate::events::refuge)?;
    add(lua, t, "object", |_, s, component: u16| Ok(match s.game().ui.overrides.get(&component).and_then(|o| o.model) {
        Some(ModelRef::Object { id, .. }) => Some(id),
        _ => None,
    }))?;
    add(lua, t, "modal", |_, s, (): ()| Ok(s.game().ui.main))?;
    add(lua, t, "varp", |_, s, id: usize| Ok(s.game().varps.get(id).copied()))?;
    table.set("TICK", shared.rules.tick)?;
    table.set("dealer", shared.rules.dealer.as_deref())?;
    let (shared, own): (Rc<Bus>, String) = (bus.clone(), name.to_owned());
    table.set("name", name)?;
    let s = shared.clone();
    table.set("bots", lua.create_function(move |_, (): ()| Ok(s.names()))?)?;
    let (s, me) = (shared.clone(), own);
    table.set("send", lua.create_function(move |_, (to, data): (Option<String>, Data)| Ok(s.send(&me, to.as_deref(), &data)))?)?;
    table.set("mail", lua.create_function(move |lua, (): ()| {
        let list = lua.create_table()?;
        for (from, message) in inbox.take() {
            let mail = lua.create_table()?;
            mail.set("from", &*from)?;
            mail.set("message", message)?;
            list.push(mail)?;
        }
        Ok(list)
    })?)?;
    let s = shared.clone();
    table.set("get", lua.create_function(move |_, key: String| Ok(s.get(&key)))?)?;
    let s = shared.clone();
    table.set("set", lua.create_function(move |_, (key, value): (String, Data)| { s.set(key, value); Ok(()) })?)?;
    table.set("claim", lua.create_function(move |_, (key, value, was): (String, Data, Data)| {
        let free = shared.get(&key) == was;
        if free {
            shared.set(key, value);
        }
        Ok(free)
    })?)?;
    let b = bus.clone();
    table.set("note", lua.create_function(move |_, key: String| Ok(b.note(&key)))?)?;
    let b = bus.clone();
    table.set("module", { let b = bus.clone(); lua.create_function(move |_, name: String| Ok(b.module(&name).map(|m| m.to_string())))? })?;
    table.set("setNote", lua.create_function(move |_, (key, value): (String, Data)| b.set_note(&key, value).map_err(Error::runtime))?)?;
    table.set("time", lua.create_function(|_, ()| Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)))?)?;
    table.set("traceback", lua.create_function(|lua, text: String| lua.traceback(Some(&text), 1))?)?;
    // Whether a name matches, for what has no index.
    table.set("matches", lua.create_function(|lua, (name, text, exact_case): (String, String, bool)| {
        self::shared(lua)?.matches(&Pattern { text, exact_case, literal: false }, &name).map_err(Error::runtime)
    })?)?;
    // Searches take little, but a script could make up new ones forever.
    table.set("forget", lua.create_function(|lua, (): ()| Ok(lua.app_data_mut::<Queries>().map(|mut q| *q = Queries::default()).is_some()))?)?;
    table.set("BACKPACK", BACKPACK)?;
    table.set("WORN", WORN)?;
    Ok(table)
}
