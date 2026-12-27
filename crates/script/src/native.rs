//! What scripts are given to see and do, in its simplest form. The prelude makes the rest from it.

use crate::{Data, Ids, Kind, Pattern, SESSION, Shared};
use lc_cache::{Assets, CollisionMap};
use lc_client::{Entity, Game, Goal, Item, Reach, Session, Verb};
use mlua::{AnyUserData, Error, FromLua, FromLuaMulti, IntoLuaMulti, Lua, Result, Table, Value};
use regex_lite::Regex;
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// Components of the backpack and of what is worn.
const BACKPACK: u16 = 3214;
const WORN: u16 = 1688;

const SKILLS: [&str; 21] = [
    "Attack", "Defence", "Strength", "Hitpoints", "Ranged", "Prayer", "Magic", "Cooking", "Woodcutting", "Fletching", "Fishing",
    "Firemaking", "Crafting", "Smithing", "Mining", "Herblore", "Agility", "Thieving", "Slayer", "Farming", "Runecraft",
];

fn with<R>(lua: &Lua, act: impl FnOnce(&mut Session) -> Result<R>) -> Result<R> {
    lua.named_registry_value::<AnyUserData>(SESSION)?.borrow_mut_scoped(act)?
}

type Name = Option<Pattern>;

/// The prelude passes text, whether case matters, and whether it is literal.
impl FromLua for Pattern {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        let table = Table::from_lua(value, lua)?;
        Ok(Pattern { text: table.get(1)?, exact_case: table.get(2)?, literal: table.get(3)? })
    }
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

/// Types that are asked for. `None` for all.
fn wanted(lua: &Lua, assets: &Assets, kind: Kind, name: Name) -> Result<Option<Ids>> {
    let Some(pattern) = name else { return Ok(None) };
    shared(lua)?.matching(&assets.config, kind, &pattern).map(Some).map_err(Error::runtime)
}

fn is_wanted(ids: &Option<Ids>, id: u16) -> bool {
    ids.as_ref().is_none_or(|ids| ids.binary_search(&id).is_ok())
}

/// Options that a type offers, with the numbers they are used by.
fn options(lua: &Lua, ops: &[Option<Box<str>>]) -> Result<Table> {
    let list = lua.create_table()?;
    for (op, i) in ops.iter().zip(1..) {
        if let Some(text) = op.as_deref().filter(|t| !t.eq_ignore_ascii_case("hidden")) {
            let option = lua.create_table()?;
            option.set("text", text)?;
            option.set("opIndex", i)?;
            list.push(option)?;
        }
    }
    Ok(list)
}

/// Tells how far things are and whether there is a way to them.
struct Surveyor {
    base: (i32, i32),
    me: (i32, i32),
    /// Holding on to this makes any change to it go to a copy.
    map: Arc<CollisionMap>,
    reach: OnceCell<Reach>,
}

/// The last one of a bot.
struct Survey(RefCell<Option<Rc<Surveyor>>>);

impl Surveyor {
    /// One that was made earlier will do as long as the player and the map stay as they are.
    fn of(lua: &Lua, game: &Game) -> Rc<Self> {
        let (me, map) = (game.me.entity.tile(), &game.collision[game.level as usize & 3]);
        if lua.app_data_ref::<Survey>().is_none() {
            lua.set_app_data(Survey(RefCell::default()));
        }
        let make = || Rc::new(Surveyor { base: game.base, me, map: map.clone(), reach: OnceCell::new() });
        let Some(last) = lua.app_data_ref::<Survey>() else { return make() };
        let mut last = last.0.borrow_mut();
        match &*last {
            Some(s) if (s.me, s.base) == (me, game.base) && Arc::ptr_eq(&s.map, map) => s.clone(),
            _ => last.insert(make()).clone(),
        }
    }

    fn distance(&self, (x, z): (i32, i32)) -> i32 {
        (x - self.me.0).abs().max((z - self.me.1).abs())
    }

    fn reaches(&self, (x, z): (i32, i32), goal: Goal) -> bool {
        let reach = self.reach.get_or_init(|| Reach::new(&self.map, (self.me.0 - self.base.0, self.me.1 - self.base.1)));
        reach.reaches(&self.map, (x - self.base.0, z - self.base.1), goal)
    }
}

/// Something found, before anything is made of it for Lua.
struct Found<'a, T> {
    thing: T,
    name: &'a str,
    ops: &'a [Option<Box<str>>],
    tile: (i32, i32),
    goal: Goal,
}

/// What a search wants: everything, or the best that has an option and maybe has to be reachable.
struct Wish {
    one: bool,
    reachable: bool,
    option: Option<Either>,
}

enum Either {
    Number(usize),
    Name(Rc<Regex>, Option<Rc<Regex>>),
}

impl FromLua for Wish {
    fn from_lua(value: Value, lua: &Lua) -> Result<Self> {
        let Value::Table(table) = value else { return Ok(Wish { one: false, reachable: false, option: None }) };
        let shared = shared(lua)?;
        let regex = |p: Pattern| shared.regex(&p).map_err(Error::runtime);
        let option = match table.get("option")? {
            Value::Nil => None,
            Value::Integer(n) => Some(Either::Number(usize::try_from(n).unwrap_or(0))),
            value => {
                let pattern = Pattern::from_lua(value, lua)?;
                let literal = pattern.literally().map(regex).transpose()?;
                Some(Either::Name(regex(pattern)?, literal))
            }
        };
        Ok(Wish { one: true, reachable: table.get("reachable")?, option })
    }
}

impl Wish {
    fn offers(&self, ops: &[Option<Box<str>>]) -> bool {
        let shown = |op: &Option<Box<str>>| op.as_deref().is_some_and(|t| !t.eq_ignore_ascii_case("hidden"));
        match &self.option {
            None => true,
            Some(Either::Number(n)) => n.checked_sub(1).and_then(|i| ops.get(i)).is_some_and(shown),
            Some(Either::Name(regex, literal)) => {
                ops.iter().filter(|op| shown(op)).filter_map(|op| op.as_deref()).any(|t| regex.is_match(t) || literal.as_ref().is_some_and(|l| l.is_match(t)))
            }
        }
    }

    /// Makes tables, nearest first, or just that of the best: with the shortest name, then one that
    /// can be reached, then the nearest.
    fn grant<T>(&self, lua: &Lua, game: &Game, mut found: Vec<Found<T>>, describe: impl Fn(&Table, &T) -> Result<()>) -> Result<Value> {
        let survey = Surveyor::of(lua, game);
        let make = |f: &Found<T>, reachable: bool| {
            let table = lua.create_table_with_capacity(0, 20)?;
            table.raw_set("name", f.name)?;
            table.raw_set("x", f.tile.0)?;
            table.raw_set("z", f.tile.1)?;
            table.raw_set("distance", survey.distance(f.tile))?;
            table.raw_set("reachable", reachable)?;
            table.raw_set("optionsWithIndex", options(lua, f.ops)?)?;
            describe(&table, &f.thing)?;
            Ok::<_, Error>(table)
        };
        if !self.one {
            found.sort_by_key(|f| survey.distance(f.tile));
            let list = lua.create_table_with_capacity(found.len(), 0)?;
            for f in &found {
                list.raw_push(make(f, survey.reaches(f.tile, f.goal))?)?;
            }
            return Ok(Value::Table(list));
        }
        found.retain(|f| self.offers(f.ops));
        found.sort_by_key(|f| (f.name.chars().count(), survey.distance(f.tile)));
        let reachable = found.iter().find(|f| survey.reaches(f.tile, f.goal));
        let best = reachable.or(found.first().filter(|_| !self.reachable));
        best.map_or(Ok(Value::Nil), |f| make(f, reachable.is_some()).map(Value::Table))
    }
}

const NEXT_TO: Goal = Goal::Beside { width: 1, length: 1, blocked_sides: 0 };

fn describe(table: &Table, e: &Entity, now: i64) -> Result<()> {
    let known = e.total_health > 0;
    table.set("hp", known.then_some(e.health))?;
    table.set("maxHp", known.then_some(e.total_health))?;
    table.set("healthPercent", known.then_some(e.health as f64 * 100.0 / e.total_health as f64))?;
    table.set("inCombat", e.combat_until > now)?;
    table.set("animId", e.anim)?;
    table.set("spotanimId", e.spotanim.as_ref().map_or(-1, |s| s.id as i32))
}

fn npcs(lua: &Lua, s: &mut Session, (name, wish): (Name, Wish)) -> Result<Value> {
    let (ids, game, config) = (wanted(lua, s.assets(), Kind::Npc, name)?, s.game(), &s.assets().config);
    let found = game.npcs.iter().filter(|n| is_wanted(&ids, n.kind)).filter_map(|npc| {
        let kind = config.npcs.get(npc.kind as usize)?;
        Some(Found { name: kind.name.as_deref()?, ops: &kind.op, tile: npc.entity.tile(), goal: NEXT_TO, thing: (npc, kind) })
    });
    wish.grant(lua, game, found.collect(), |table, (npc, kind)| {
        table.raw_set("kind", "npc")?;
        table.raw_set("id", npc.kind)?;
        table.raw_set("index", npc.index)?;
        table.raw_set("combatLevel", kind.vislevel.max(0))?;
        table.raw_set("size", kind.size)?;
        describe(table, &npc.entity, s.cycle())
    })
}

fn players(lua: &Lua, s: &mut Session, wish: Wish) -> Result<Value> {
    let game = s.game();
    let found = game.players.iter().filter_map(|p| {
        let looks = p.appearance.as_deref()?;
        Some(Found { name: &looks.name, ops: &[], tile: p.entity.tile(), goal: NEXT_TO, thing: (p, looks) })
    });
    wish.grant(lua, game, found.collect(), |table, (player, looks)| {
        table.raw_set("kind", "player")?;
        table.raw_set("index", player.index)?;
        table.raw_set("combatLevel", looks.combat_level)?;
        table.raw_set("headicons", looks.headicons)?;
        describe(table, &player.entity, s.cycle())
    })
}

fn locs(lua: &Lua, s: &mut Session, (name, wish): (Name, Wish)) -> Result<Value> {
    let (game, assets) = (s.game(), s.assets());
    let config = &assets.config;
    // Without a pattern, everything that has a name.
    let name = name.unwrap_or(Pattern { text: String::new(), exact_case: false, literal: false });
    let ids = wanted(lua, assets, Kind::Loc, Some(name))?.unwrap_or_default();
    let found = shared(lua)?.find_locs(game, config, &ids).into_iter().filter_map(|(loc, shown)| {
        let (own, kind) = (config.locs.get(loc.id as usize)?, config.locs.get(shown as usize)?);
        Some(Found { name: kind.name.as_deref()?, ops: &kind.op, tile: (loc.x, loc.z), goal: Goal::of_loc(own, loc.shape, loc.angle), thing: loc })
    });
    wish.grant(lua, game, found.collect(), |table, loc| {
        table.raw_set("id", loc.id)?;
        table.raw_set("level", loc.level)?;
        table.raw_set("shape", loc.shape)?;
        table.raw_set("angle", loc.angle)
    })
}

fn ground_items(lua: &Lua, s: &mut Session, (name, wish): (Name, Wish)) -> Result<Value> {
    let (ids, game, config) = (wanted(lua, s.assets(), Kind::Obj, name)?, s.game(), &s.assets().config);
    let here = game.ground_items.iter().filter(|i| i.level == game.level && is_wanted(&ids, i.id));
    let found = here.filter_map(|item| {
        let kind = config.objs.get(item.id as usize)?;
        Some(Found { name: kind.name.as_deref()?, ops: &kind.op, tile: (item.x, item.z), goal: Goal::Tile, thing: item })
    });
    wish.grant(lua, game, found.collect(), |table, item| {
        table.raw_set("id", item.id)?;
        table.raw_set("count", item.count)
    })
}

fn items(lua: &Lua, s: &mut Session, component: u16) -> Result<Table> {
    let (list, config) = (lua.create_table()?, &s.assets().config);
    for (slot, item) in s.game().ui.inventory(component).iter().enumerate() {
        let Some(Item { id, count }) = *item else { continue };
        let Some(kind) = config.objs.get(id as usize) else { continue };
        let table = lua.create_table()?;
        table.set("slot", slot)?;
        table.set("id", id)?;
        table.set("name", kind.name.as_deref())?;
        table.set("count", count)?;
        table.set("optionsWithIndex", options(lua, &kind.iop)?)?;
        list.push(table)?;
    }
    Ok(list)
}

fn player(lua: &Lua, s: &mut Session, (): ()) -> Result<Table> {
    let game = s.game();
    let (table, (x, z), health) = (lua.create_table()?, game.me.entity.tile(), game.stats[3]);
    table.set("name", game.me.name())?;
    table.set("combatLevel", game.me.appearance.as_ref().map_or(0, |a| a.combat_level))?;
    describe(&table, &game.me.entity, s.cycle())?;
    table.set("hp", health.level)?;
    table.set("maxHp", health.base)?;
    table.set("isDead", health.level == 0)?;
    for (key, value) in [("x", x), ("z", z), ("worldX", x), ("worldZ", z), ("level", game.level as i32)] {
        table.set(key, value)?;
    }
    table.set("runEnergy", game.run_energy)?;
    table.set("runWeight", game.run_weight)?;
    table.set("moving", game.destination.is_some())?;
    Ok(table)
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
pub fn functions(lua: &Lua, shared: &Rc<Shared>, name: &str) -> Result<Table> {
    let table = lua.create_table()?;
    fn add<A: FromLuaMulti, R: IntoLuaMulti>(lua: &Lua, table: &Table, name: &str, act: impl Fn(&Lua, &mut Session, A) -> Result<R> + 'static) -> Result<()> {
        table.set(name, lua.create_function(move |lua, args: A| with(lua, |s| act(lua, s, args)))?)
    }
    let t = &table;
    add(lua, t, "npcs", npcs)?;
    add(lua, t, "players", players)?;
    add(lua, t, "locs", locs)?;
    add(lua, t, "groundItems", ground_items)?;
    add(lua, t, "items", items)?;
    add(lua, t, "player", player)?;
    add(lua, t, "skills", skills)?;
    add(lua, t, "dialog", dialog)?;
    add(lua, t, "walk", walk)?;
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
    add(lua, t, "command", |_, s, text: String| { s.command(&text); Ok(()) })?;
    add(lua, t, "logout", |_, s, (): ()| Ok(s.logout()))?;
    add(lua, t, "design", |_, s, female: bool| { let design = s.default_design(female); s.save_design(&design); Ok(()) })?;
    add(lua, t, "hasTab", |_, s, tab: usize| Ok(s.game().ui.tabs.get(tab).is_some_and(Option::is_some)))?;
    add(lua, t, "modal", |_, s, (): ()| Ok(s.game().ui.main))?;
    add(lua, t, "varp", |_, s, id: usize| Ok(s.game().varps.get(id).copied()))?;
    let (shared, own): (Rc<Shared>, String) = (shared.clone(), name.to_owned());
    table.set("name", name)?;
    let s = shared.clone();
    table.set("bots", lua.create_function(move |_, (): ()| Ok(s.bus.names()))?)?;
    let (s, me) = (shared.clone(), own.clone());
    table.set("send", lua.create_function(move |_, (to, data): (Option<String>, Data)| Ok(s.bus.send(&me, to.as_deref(), &data)))?)?;
    let (s, me) = (shared.clone(), own);
    table.set("mail", lua.create_function(move |lua, (): ()| {
        let list = lua.create_table()?;
        for (from, message) in s.bus.collect(&me) {
            let mail = lua.create_table()?;
            mail.set("from", &*from)?;
            mail.set("message", message)?;
            list.push(mail)?;
        }
        Ok(list)
    })?)?;
    let s = shared.clone();
    table.set("get", lua.create_function(move |_, key: String| Ok(s.bus.get(&key)))?)?;
    let s = shared.clone();
    table.set("set", lua.create_function(move |_, (key, value): (String, Data)| { s.bus.set(key, value); Ok(()) })?)?;
    table.set("claim", lua.create_function(move |_, (key, value, was): (String, Data, Data)| {
        let free = shared.bus.get(&key) == was;
        if free {
            shared.bus.set(key, value);
        }
        Ok(free)
    })?)?;
    table.set("traceback", lua.create_function(|lua, text: String| lua.traceback(Some(&text), 1))?)?;
    // Whether a name matches, for what has no index.
    table.set("matches", lua.create_function(|lua, (name, pattern): (String, Pattern)| {
        Ok(self::shared(lua)?.regex(&pattern).map_err(Error::runtime)?.is_match(&name))
    })?)?;
    table.set("BACKPACK", BACKPACK)?;
    table.set("WORN", WORN)?;
    Ok(table)
}
