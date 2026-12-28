//! Plays the characters of many users in one process, for as long as it runs. Whoever keeps their
//! scripts tells it what to play, and the users' agents take their own characters by hand now and then.
//!
//! Everything goes over sockets in a folder, as JSON, one message per line:
//!
//! - `control.sock` for the keeper. See [`Host::order`] for what it can ask, and [`Host::tell`] for what
//!   it hears.
//! - `USER/play.sock` for each user's agent: the Model Context Protocol, about that user's characters
//!   and no others. `lc relay` connects it to standard input and output.

use crate::{Result, credentials, mcp::{answer, base64, text}, rules, shot::{Studio, png}};
use lc_client::{Session, Target};
use lc_net::{Driver, Files, Link, SessionId, World};
use lc_script::{BACKPACK, Bot, Bus, Data, Output, SKILLS, Shared, Status, WORN};
use lc_view::{HEIGHT, WIDTH};
use serde_json::{Map, Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    fs,
    io::{self, BufRead, ErrorKind, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

/// The server sends to everyone within a few of these, and nobody watches the screen.
const GATHER: Duration = Duration::from_millis(10);
/// An agent that asks nothing for this long lets go of a character, whose own script then goes on.
const LET_GO: Duration = Duration::from_secs(20);
const BEAT: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(30);
/// A turn takes milliseconds. After this long, a script has found a way to hang that nothing else ends.
const HUNG: Duration = Duration::from_secs(15);
/// What a character may print between two turns, in lines and letters.
const LINES: usize = 100;
const LETTERS: usize = 1000;
/// Bytes that may wait for someone who does not read them.
const BACKLOG: usize = 32 << 20;
const LONGEST: u64 = 300_000;

type Said = Rc<RefCell<VecDeque<Output>>>;

/// Someone on a socket.
struct Peer {
    stream: UnixStream,
    input: Vec<u8>,
    output: Vec<u8>,
    /// Which user's agent this is. The keeper is nobody's.
    user: Option<String>,
    /// Whether it wants to hear what happens.
    listens: bool,
    gone: bool,
}

impl Peer {
    fn send(&mut self, message: &Value) {
        if self.output.len() > BACKLOG {
            self.gone = true;
            return;
        }
        self.output.extend(message.to_string().as_bytes());
        self.output.push(b'\n');
    }

    /// Writes what fits, and returns the lines that have come in.
    fn exchange(&mut self) -> Vec<String> {
        while !self.output.is_empty() {
            match self.stream.write(&self.output) {
                Ok(n) if n > 0 => drop(self.output.drain(..n)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => {
                    self.gone = true;
                    break;
                }
            }
        }
        let mut buffer = [0; 16 * 1024];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => self.gone = true,
                Ok(n) => {
                    self.input.extend(&buffer[..n]);
                    if self.input.len() <= BACKLOG {
                        continue;
                    }
                    self.gone = true;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => self.gone |= e.kind() != ErrorKind::WouldBlock,
            }
            break;
        }
        let Some(end) = self.input.iter().rposition(|&b| b == b'\n') else { return Vec::new() };
        let lines: Vec<u8> = self.input.drain(..=end).collect();
        String::from_utf8_lossy(&lines).lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect()
    }
}

/// Code of an agent that is running, and who waits for what comes of it.
struct Job {
    peer: u64,
    request: Value,
    number: u64,
    limit: Duration,
    until: Instant,
    printed: Vec<String>,
}

/// A character in the hands of an agent.
struct Hand {
    bot: Bot,
    said: Said,
    used: Instant,
    jobs: Vec<Job>,
}

struct Script {
    version: String,
    code: String,
}

struct Character {
    user: String,
    login: (String, String),
    id: Option<SessionId>,
    /// When to log in again.
    retry: Instant,
    /// What should run when nobody plays by hand, and what does.
    script: Option<Script>,
    own: Option<(Bot, Said)>,
    /// What its script said that it is doing, and since when.
    doing: Option<(String, u64)>,
    hand: Option<Hand>,
    deaths: u32,
}

impl Character {
    /// Nothing while no code of its user runs.
    fn doing(&self) -> Option<Value> {
        let (what, at) = self.doing.as_ref().filter(|_| self.own.is_some() || self.hand.is_some())?;
        Some(json!({ "text": what, "at": at }))
    }
}

/// What a script says now, and since when it says so, in milliseconds since 1970.
fn since(what: String, was: &Option<(String, u64)>) -> Option<(String, u64)> {
    if what.is_empty() {
        return None;
    }
    let at = was.as_ref().filter(|(w, _)| *w == what).map(|(_, at)| *at);
    Some((what, at.unwrap_or_else(|| UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64))))
}

struct User {
    bus: Rc<Bus>,
    /// Where the notes of this user's scripts are kept.
    notes: PathBuf,
    door: UnixListener,
}

/// What the watchdog looks at: when the latest turn began, and whose script runs.
type Pulse = Arc<Mutex<(Instant, String)>>;

struct Host {
    world: World,
    files: Files,
    driver: Driver,
    shared: Rc<Shared>,
    dir: PathBuf,
    guide: String,
    door: UnixListener,
    users: BTreeMap<String, User>,
    characters: BTreeMap<String, Character>,
    ids: BTreeMap<SessionId, String>,
    leaving: Vec<(SessionId, Instant)>,
    peers: BTreeMap<u64, Peer>,
    /// Numbers for peers and pieces of code.
    count: u64,
    /// Whose script hung the process that ran before this one.
    froze: Option<String>,
    pulse: Pulse,
    beaten: Instant,
    quit: Option<Instant>,
}

fn listen(at: &Path) -> Result<UnixListener> {
    let _ = fs::remove_file(at);
    let door = UnixListener::bind(at).map_err(|e| format!("{}: {e}", at.display()))?;
    door.set_nonblocking(true)?;
    Ok(door)
}

fn to_json(data: &Data) -> Value {
    match data {
        Data::Nil => Value::Null,
        Data::Bool(v) => json!(v),
        Data::Int(v) => json!(v),
        Data::Float(v) => json!(v),
        Data::Text(v) => json!(String::from_utf8_lossy(v)),
        Data::Table(pairs) => {
            // A list has the keys from 1 on, in any order here.
            let mut list: Vec<_> = pairs.iter().filter_map(|(k, v)| if let Data::Int(k) = k { Some((*k, v)) } else { None }).collect();
            list.sort_by_key(|(k, _)| *k);
            if !pairs.is_empty() && list.len() == pairs.len() && list.iter().zip(1..).all(|((k, _), i)| *k == i) {
                return list.iter().map(|(_, v)| to_json(v)).collect();
            }
            let key = |k: &Data| if let Data::Text(t) = k { String::from_utf8_lossy(t).into_owned() } else { to_json(k).to_string() };
            Value::Object(pairs.iter().map(|(k, v)| (key(k), to_json(v))).collect::<Map<_, _>>())
        }
    }
}

fn from_json(value: &Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(v) => Data::Bool(*v),
        Value::Number(n) => n.as_i64().map_or_else(|| Data::Float(n.as_f64().unwrap_or(0.0)), Data::Int),
        Value::String(v) => Data::Text(v.as_bytes().to_vec()),
        Value::Array(list) => Data::Table(list.iter().zip(1..).filter(|(v, _)| !v.is_null()).map(|(v, i)| (Data::Int(i), from_json(v))).collect()),
        Value::Object(map) => Data::Table(map.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (Data::Text(k.as_bytes().to_vec()), from_json(v))).collect()),
    }
}

/// What a character is, has and sees, for those who only look.
fn state(s: &Session) -> Value {
    let (game, objs) = (s.game(), &s.assets().config.objs);
    let ((x, z), health) = (game.me.entity.tile(), game.stats[3]);
    let items = |component| -> Vec<Value> {
        let slots = game.ui.inventory(component).iter().enumerate();
        slots.filter_map(|(slot, item)| item.map(|i| json!({ "slot": slot, "id": i.id, "count": i.count, "name": objs.get(i.id as usize).and_then(|o| o.name.as_deref()) }))).collect()
    };
    let skills: Vec<_> = SKILLS.iter().zip(&game.stats).map(|(name, s)| json!({ "name": name, "level": s.level, "baseLevel": s.base, "experience": s.xp })).collect();
    let me = Some(Target::Player(game.pid));
    let kind = |t: Option<Target>| match t { Some(Target::Player(_)) => "player", Some(Target::Npc(_)) => "npc", None => "none" };
    let blows: Vec<_> = game.record.blows.iter().flatten().map(|b| {
        json!({ "type": if b.to == me { "damage_taken" } else { "damage_dealt" }, "damage": b.damage, "tick": b.tick, "observationId": b.tick, "sourceType": kind(b.from), "targetType": kind(b.to), "mine": b.from == me })
    }).collect();
    json!({
        "inGame": true, "tick": game.record.ticks,
        "player": { "name": game.me.name(), "worldX": x, "worldZ": z, "level": game.level, "hp": health.level, "maxHp": health.base, "isDead": health.level == 0,
            "combatLevel": game.me.appearance.as_ref().map_or(0, |a| a.combat_level) },
        "inventory": items(BACKPACK), "equipment": items(WORN), "skills": skills, "combatEvents": blows,
    })
}

fn tools() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({ "name": name, "description": description, "inputSchema": { "type": "object", "properties": properties, "required": required } })
    };
    let bot = json!({ "type": "string", "description": "Name of one of your characters" });
    json!([
        tool(
            "scripting_guide",
            "How to write Lua for your characters, with every function there is. Without arguments: the essentials and the list of sections. \
             Look a function up here instead of guessing its name.",
            json!({ "section": { "type": "string", "description": "Name of a section to read, or a part of it. \"all\" for the whole guide" },
                "search": { "type": "string", "description": "Shows the lines that contain this, such as \"withdraw\"" } }),
            &[]
        ),
        tool("list_bots", "Your characters: where they are, how they are doing, and who is playing them.", json!({}), &[]),
        tool(
            "run_lua",
            "Takes a character into your hands and runs Lua with it. Answers with what the code printed and returned. The character's own script \
             stops for it, and starts again from the top 20 seconds after your last call.",
            json!({ "bot": bot, "code": { "type": "string" }, "timeout_ms": { "type": "integer", "description": "30000 if left out, 300000 at most. Then the code is stopped" } }),
            &["bot", "code"]
        ),
        tool("screenshot", "A picture of what a player would see.", json!({ "bot": bot }), &["bot"]),
        tool("let_go", "Gives a character back to its own script at once.", json!({ "bot": bot }), &["bot"]),
    ])
}

/// The part of the guide that someone asks for.
fn guide(all: &str, section: Option<&str>, search: Option<&str>) -> String {
    let level = |l: &str| (l.starts_with("## ") || l.starts_with("### ")).then(|| l.bytes().take_while(|&b| b == b'#').count());
    if let Some(wanted) = search.map(str::to_lowercase).filter(|s| !s.is_empty()) {
        let mut found: Vec<_> = all.lines().filter(|l| l.to_lowercase().contains(&wanted)).collect();
        let more = found.len().saturating_sub(40);
        found.truncate(40);
        return match (found.is_empty(), more) {
            (true, _) => format!("Nothing in the guide has \"{wanted}\"."),
            (_, 0) => found.join("\n"),
            _ => format!("{}\n({more} more)", found.join("\n")),
        };
    }
    let names = || all.lines().filter(|l| level(l).is_some()).map(|l| format!("- {}", l.trim_start_matches('#').trim())).collect::<Vec<_>>().join("\n");
    match section.map(str::to_lowercase) {
        None => {
            let start: Vec<_> = all.lines().take_while(|l| level(l).is_none()).collect();
            format!("{}\n\n## Sections\n\nAsk for one with `section`:\n{}", start.join("\n").trim(), names())
        }
        Some(wanted) if wanted == "all" => all.to_owned(),
        Some(wanted) => {
            let lines: Vec<_> = all.lines().collect();
            let named = |exact: bool| lines.iter().position(|l| {
                let name = l.trim_start_matches('#').trim().to_lowercase();
                level(l).is_some() && if exact { name == wanted } else { name.contains(&wanted) }
            });
            let Some(from) = named(true).or_else(|| named(false)) else { return format!("There is no section \"{wanted}\". There are:\n{}", names()) };
            let depth = level(lines[from]);
            let to = lines[from + 1..].iter().position(|l| level(l).is_some_and(|d| Some(d) <= depth)).map_or(lines.len(), |n| from + 1 + n);
            lines[from..to].join("\n")
        }
    }
}

impl Host {
    /// To the keeper, about what happens.
    fn tell(&mut self, message: Value) {
        self.peers.values_mut().filter(|p| p.listens).for_each(|p| p.send(&message));
    }

    fn log(&mut self, name: &str, line: &str) {
        self.tell(json!({ "t": "log", "name": name, "text": line }));
    }

    fn reply(&mut self, peer: u64, message: &Value) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.send(message);
        }
    }

    fn session(&self, name: &str) -> Option<&Session> {
        self.driver.session(self.characters.get(name)?.id?).filter(|s| s.is_in_game())
    }

    fn voice() -> (Said, impl Fn(Output) + 'static) {
        let said = Said::default();
        let to = said.clone();
        (said, move |output| {
            let mut to = to.borrow_mut();
            match output {
                Output::Print(_) if to.len() > LINES => {}
                Output::Print(_) if to.len() == LINES => to.push_back(Output::Print("(and more, which is left out)".into())),
                Output::Print(mut line) => {
                    if let Some((end, _)) = line.char_indices().nth(LETTERS) {
                        line.truncate(end);
                    }
                    to.push_back(Output::Print(line));
                }
                Output::Doing(what) => {
                    // Only the latest one matters.
                    to.retain(|o| !matches!(o, Output::Doing(_)));
                    to.push_back(Output::Doing(what));
                }
                other => to.push_back(other),
            }
        })
    }

    // ------------------------------------------------------------------------------- The keeper

    /// What the keeper asks for in `do`:
    ///
    /// - `roster` with `users`, each with a `user`, a file for its `notes`, and `characters` with `name`,
    ///   `username` and `password`: who plays. Logs in who is new and logs out who is not there any more.
    ///   From then on, this peer hears what happens.
    /// - `play` with `name`, `version` and `code`: the script of a character from now on
    /// - `library` with `user` and `modules`: code by name that this user's scripts can load with `use`
    /// - `stop` with `name`: no script any more
    /// - `check` with `id` and `code`: whether it can be read, answered with `checked`
    /// - `state` with `id` and `name`: how a character is doing
    /// - `doing` with `id`: what every script says that it is doing, answered with `doing`
    /// - `quit`: logs everyone out and ends
    fn order(&mut self, peer: u64, m: &Value) -> Result {
        let word = |key: &str| m[key].as_str().ok_or_else(|| format!("needs '{key}'"));
        match word("do")? {
            "roster" => {
                self.roster(m["users"].as_array().ok_or("needs 'users'")?)?;
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.listens = true;
                }
                // Whoever kept the scripts before may be gone without a word.
                for c in self.characters.values_mut() {
                    (c.script, c.own) = (None, None);
                }
                let froze = self.froze.take();
                self.reply(peer, &json!({ "t": "ready", "froze": froze }));
            }
            "play" => {
                let c = self.characters.get_mut(word("name")?).ok_or("no such character")?;
                c.own = None;
                c.script = Some(Script { version: word("version")?.into(), code: word("code")?.into() });
            }
            "library" => {
                let user = self.users.get(word("user")?).ok_or("no such user")?;
                let modules = m["modules"].as_object().ok_or("needs 'modules'")?;
                user.bus.stock(modules.iter().filter_map(|(name, code)| Some((name.clone(), code.as_str()?.into()))).collect());
            }
            "stop" => {
                if let Some(c) = self.characters.get_mut(word("name")?) {
                    (c.script, c.own) = (None, None);
                }
            }
            "check" => {
                let error = lc_script::check("script.lua", word("code")?).err();
                self.reply(peer, &json!({ "t": "checked", "id": m["id"], "error": error }));
            }
            "state" => {
                let state = self.session(word("name")?).map(state);
                self.reply(peer, &json!({ "t": "state", "id": m["id"], "state": state }));
            }
            "doing" => {
                let all: serde_json::Map<_, _> = self.characters.iter().filter_map(|(name, c)| Some((name.clone(), c.doing()?))).collect();
                self.reply(peer, &json!({ "t": "doing", "id": m["id"], "characters": all }));
            }
            "quit" => {
                let ids: Vec<_> = self.characters.values_mut().filter_map(|c| { c.own = None; c.id }).collect();
                for id in ids {
                    if let Some(s) = self.driver.session_mut(id).filter(|s| s.is_in_game()) {
                        s.logout();
                    }
                }
                self.quit = Some(Instant::now() + Duration::from_secs(8));
            }
            other => return Err(format!("cannot '{other}'").into()),
        }
        Ok(())
    }

    fn roster(&mut self, users: &[Value]) -> Result {
        let mut stay = Vec::new();
        for u in users {
            let slug = u["user"].as_str().filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).ok_or("a user needs a plain name")?;
            if !self.users.contains_key(slug) {
                let dir = self.dir.join(slug);
                fs::create_dir_all(&dir)?;
                let notes = PathBuf::from(u["notes"].as_str().ok_or("a user needs 'notes'")?);
                let bus = Rc::<Bus>::default();
                if let Ok(Value::Object(known)) = fs::read_to_string(&notes).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
                    bus.restore_notes(known.iter().map(|(k, v)| (k.clone(), from_json(v))).collect());
                }
                self.users.insert(slug.into(), User { bus, notes, door: listen(&dir.join("play.sock"))? });
            }
            for c in u["characters"].as_array().into_iter().flatten() {
                let word = |key: &str| c[key].as_str().map(str::to_owned).ok_or_else(|| format!("a character needs '{key}'"));
                let (name, login) = (word("name")?, (word("username")?, word("password")?));
                stay.push(name.clone());
                if self.characters.get(&name).is_some_and(|c| c.user == slug && c.login == login) {
                    continue;
                }
                self.dismiss(&name);
                self.characters.insert(name, Character { user: slug.into(), login, id: None, retry: Instant::now(), script: None, own: None, doing: None, hand: None, deaths: 0 });
            }
        }
        let gone: Vec<_> = self.characters.keys().filter(|n| !stay.contains(n)).cloned().collect();
        gone.iter().for_each(|name| self.dismiss(name));
        Ok(())
    }

    /// Takes a character out of the game for good.
    fn dismiss(&mut self, name: &str) {
        self.let_go(name, "the character is no longer yours");
        let Some(id) = self.characters.remove(name).and_then(|c| c.id) else { return };
        self.ids.remove(&id);
        if let Some(s) = self.driver.session_mut(id).filter(|s| s.is_in_game()) {
            s.logout();
        }
        self.leaving.push((id, Instant::now() + Duration::from_secs(10)));
    }

    // -------------------------------------------------------------------------------- The agents

    fn ask(&mut self, peer: u64, user: &str, m: &Value) {
        let Some(id) = m.get("id").filter(|_| m.get("method").is_some()) else { return };
        let result = match m["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": crate::mcp::version(m["params"]["protocolVersion"].as_str()),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "lostcity", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Plays your characters by Lua. scripting_guide tells how, run_lua does it.",
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => {
                let params = &m["params"];
                let done = match self.call(peer, id, user, params["name"].as_str().unwrap_or_default(), &params["arguments"]) {
                    Ok(None) => return,
                    Ok(Some(content)) => answer(id, Ok(content)),
                    Err(why) => answer(id, Err(why.to_string())),
                };
                return self.reply(peer, &done);
            }
            other => return self.reply(peer, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("no method {other}") } })),
        };
        self.reply(peer, &json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    /// Returns `None` when the answer comes later.
    fn call(&mut self, peer: u64, request: &Value, user: &str, tool: &str, arguments: &Value) -> Result<Option<Value>> {
        let argument = |name: &str| arguments[name].as_str();
        match tool {
            "scripting_guide" => return Ok(Some(text(guide(&self.guide, argument("section"), argument("search"))))),
            "list_bots" => return Ok(Some(text(self.list(user)))),
            "run_lua" | "screenshot" | "let_go" => {}
            _ => return Err(format!("there is no tool {tool}").into()),
        }
        let asked = argument("bot").ok_or_else(|| format!("{tool} needs 'bot', the name of a character"))?;
        let mine = |(name, c): (&String, &Character)| (c.user == user).then(|| name.clone());
        let Some(name) = self.characters.iter().filter_map(mine).find(|n| n.eq_ignore_ascii_case(asked)) else {
            let all: Vec<_> = self.characters.iter().filter_map(mine).collect();
            return Err(format!("{asked} is not one of your characters. They are {}", all.join(", ")).into());
        };
        match tool {
            "run_lua" => {
                let code = argument("code").ok_or("run_lua needs 'code', a string")?;
                self.count += 1;
                let number = self.count;
                self.take(&name)?;
                let Some(hand) = self.characters.get_mut(&name).and_then(|c| c.hand.as_mut()) else { return Err("gone".into()) };
                hand.used = Instant::now();
                hand.bot.eval(number, code)?;
                let limit = Duration::from_millis(arguments["timeout_ms"].as_u64().unwrap_or(30_000).clamp(1, LONGEST));
                hand.jobs.push(Job { peer, request: request.clone(), number, limit, until: Instant::now() + limit, printed: Vec::new() });
                Ok(None)
            }
            "screenshot" => {
                let picture = self.picture(&name)?;
                Ok(Some(json!([{ "type": "image", "mimeType": "image/png", "data": base64(&picture) }])))
            }
            _ => {
                self.let_go(&name, "you let go of the character");
                Ok(Some(text(format!("{name} is on its own again"))))
            }
        }
    }

    fn list(&self, user: &str) -> String {
        let line = |(name, c): (&String, &Character)| {
            let Some(s) = self.session(name) else { return format!("{name}: not in the game, trying to log in") };
            let (game, (x, z)) = (s.game(), s.game().me.entity.tile());
            let who = match (&c.hand, &c.script) {
                (Some(_), _) => "in your hands",
                (None, Some(_)) => "its script is running",
                (None, None) => "NO SCRIPT is running",
            };
            let floor = if game.level > 0 { format!(" on floor {}", game.level) } else { String::new() };
            format!("{name}: at ({x}, {z}){floor}, {} of {} hitpoints, {who}{}", game.stats[3].level, game.stats[3].base, c.doing.as_ref().map_or(String::new(), |(what, _)| format!(": {what}")))
        };
        self.characters.iter().filter(|(_, c)| c.user == user).map(line).collect::<Vec<_>>().join("\n")
    }

    /// Puts a character into the hands of its user, if it is not there yet.
    fn take(&mut self, name: &str) -> Result {
        let Some(c) = self.characters.get_mut(name) else { return Err("gone".into()) };
        if c.hand.is_some() {
            return Ok(());
        }
        let had = c.own.take().is_some();
        c.doing = None;
        let bus = self.users.get(&c.user).ok_or("no such user")?.bus.clone();
        let (said, voice) = Self::voice();
        let bot = Bot::join(self.shared.clone(), bus, name, None, false, voice)?;
        c.hand = Some(Hand { bot, said, used: Instant::now(), jobs: Vec::new() });
        if had {
            self.log(name, "--- stopped: you took over by hand");
        }
        Ok(())
    }

    fn let_go(&mut self, name: &str, why: &str) {
        let Some(hand) = self.characters.get_mut(name).and_then(|c| c.hand.take()) else { return };
        for job in hand.jobs {
            self.reply(job.peer, &answer(&job.request, Err(why.to_owned())));
        }
    }

    /// Draws what a player would see now. The art takes much memory, so it only stays for the moment.
    fn picture(&mut self, name: &str) -> Result<Vec<u8>> {
        let id = self.characters.get(name).and_then(|c| c.id).ok_or("not in the game")?;
        if self.session(name).is_none() {
            return Err("not in the game".into());
        }
        let assets = self.driver.assets().clone();
        let mut studio = Studio::new(&self.world, &self.files, &self.driver)?;
        self.driver.animate(id, true);
        self.turn(Duration::from_millis(50))?;
        let pixels = match self.driver.session_mut(id).filter(|s| s.is_in_game()) {
            Some(session) => studio.draw(&assets, |v| v.draw(session).to_vec()),
            None => Err("not in the game".into()),
        };
        self.driver.animate(id, false);
        Ok(png(WIDTH, HEIGHT, &pixels?))
    }

    // ---------------------------------------------------------------------------------- The game

    /// Passes on what happens in the game to whatever plays each character.
    fn turn(&mut self, timeout: Duration) -> Result {
        self.pulse(String::new());
        for id in self.driver.turn(timeout)? {
            let Some(name) = self.ids.get(&id).cloned() else {
                if let Some(s) = self.driver.session_mut(id) {
                    while s.next_event().is_some() {}
                }
                continue;
            };
            self.pulse(name.clone());
            let (Some(session), Some(c)) = (self.driver.session_mut(id), self.characters.get_mut(&name)) else { continue };
            if !session.is_in_game() {
                // A script starts from the top when the game is back.
                c.own = None;
            }
            while let Some(event) = session.next_event() {
                if let Some(hand) = &mut c.hand {
                    hand.bot.handle(session, &event);
                } else if let Some((bot, _)) = &mut c.own {
                    bot.handle(session, &event);
                }
            }
            let now = session.game().record.deaths;
            let died = now > c.deaths && c.own.is_some();
            c.deaths = now;
            if died {
                self.log(&name, "--- died");
                self.tell(json!({ "t": "death", "name": name }));
            }
            self.hear(&name);
        }
        self.pulse(String::new());
        Ok(())
    }

    fn pulse(&self, name: String) {
        if let Ok(mut pulse) = self.pulse.lock() {
            *pulse = (Instant::now(), name);
        }
    }

    /// Passes on what a script or the code of an agent has said, and how it ended.
    fn hear(&mut self, name: &str) {
        let Some(c) = self.characters.get_mut(name) else { return };
        let mut answers = Vec::new();
        if let Some(hand) = &mut c.hand {
            for output in hand.said.take() {
                match output {
                    Output::Print(line) => {
                        if let Some(job) = hand.jobs.first_mut().filter(|j| j.printed.len() < 1000) {
                            job.printed.push(line);
                        }
                    }
                    Output::Doing(what) => c.doing = since(what, &c.doing),
                    Output::Picture => hand.bot.picture("error: use the screenshot tool for that".into()),
                    Output::Result(number, result) => {
                        let Some(i) = hand.jobs.iter().position(|j| j.number == number) else { continue };
                        let mut job = hand.jobs.remove(i);
                        hand.used = Instant::now();
                        let failed = result.is_err();
                        let result = result.unwrap_or_else(|e| format!("error: {e}"));
                        if !result.is_empty() || job.printed.is_empty() {
                            job.printed.push(if result.is_empty() { "(no result)".into() } else { result });
                        }
                        let all = job.printed.join("\n");
                        answers.push((job.peer, answer(&job.request, if failed { Err(all) } else { Ok(text(all)) })));
                    }
                }
            }
            if let Status::Failed(why) = hand.bot.status().clone() {
                self.let_go(name, &why);
            }
            for (peer, message) in answers {
                self.reply(peer, &message);
            }
            return;
        }
        let Some((bot, said)) = &c.own else { return };
        let (lines, end) = (said.take(), match bot.status() {
            Status::Done => Some(("finish", "the script finished".to_owned())),
            Status::Failed(why) => Some(("crash", format!("the script crashed: {}", why.lines().take(4).map(str::trim).collect::<Vec<_>>().join(" | ")))),
            _ => bot.blown().map(|why| ("fuse", why)),
        });
        for output in lines {
            match output {
                Output::Print(line) => self.log(name, &line),
                Output::Doing(what) => {
                    if let Some(c) = self.characters.get_mut(name) {
                        c.doing = since(what, &c.doing);
                    }
                }
                Output::Picture => {
                    if let Some((bot, _)) = self.characters.get(name).and_then(|c| c.own.as_ref()) {
                        bot.picture("error: scripts have no screen here".into());
                    }
                }
                Output::Result(..) => {}
            }
        }
        if let Some((why, text)) = end {
            if let Some(c) = self.characters.get_mut(name) {
                (c.script, c.own) = (None, None);
            }
            self.log(name, &format!("--- stopped: {text}"));
            self.tell(json!({ "t": "end", "name": name, "why": why, "text": text }));
        }
    }

    /// Logs in who is not there, starts scripts, and takes back characters that nobody uses.
    fn tend(&mut self) {
        let now = Instant::now();
        let names: Vec<_> = self.characters.keys().cloned().collect();
        for name in names {
            let Some(c) = self.characters.get_mut(&name) else { continue };
            match c.id {
                None if self.quit.is_none() && now >= c.retry => {
                    let (credentials, options) = credentials(c.login.0.clone(), c.login.1.clone());
                    let id = self.driver.add(credentials, options);
                    c.id = Some(id);
                    self.ids.insert(id, name.clone());
                }
                Some(id) if self.quit.is_none() => {
                    if let Some(Link::Closed(why)) = self.driver.link(id) {
                        eprintln!("{name}: {why}");
                        (c.id, c.own, c.retry) = (None, None, now + RETRY);
                        self.ids.remove(&id);
                        self.driver.remove(id);
                    }
                }
                _ => {}
            }
            // Code that takes too long, and hands that have nothing to do.
            let mut late = Vec::new();
            if let Some(hand) = &mut c.hand {
                while let Some(i) = hand.jobs.iter().position(|j| now > j.until) {
                    late.push(hand.jobs.remove(i));
                }
                if !late.is_empty() {
                    hand.used = now;
                    let _ = hand.bot.stop();
                }
            }
            let idle = c.hand.as_ref().is_some_and(|h| h.jobs.is_empty() && now > h.used + LET_GO);
            let there = self.session(&name).is_some();
            for mut job in late {
                job.printed.push(if there { format!("stopped after {} s, as it was still running. Long work belongs in the character's script", job.limit.as_secs()) } else { "the character is not in the game right now".into() });
                self.reply(job.peer, &answer(&job.request, Err(job.printed.join("\n"))));
            }
            if idle {
                self.let_go(&name, "");
            }
            let Some(c) = self.characters.get_mut(&name) else { continue };
            if there && c.hand.is_none() && c.own.is_none() && self.quit.is_none()
                && let (Some(script), Some(user)) = (&c.script, self.users.get(&c.user))
            {
                let (said, voice) = Self::voice();
                let file = format!("{name}.lua");
                match Bot::join(self.shared.clone(), user.bus.clone(), &name, Some((&file, &script.code)), true, voice) {
                    Ok(bot) => {
                        let line = format!("--- script started, version {}", script.version);
                        (c.own, c.doing) = (Some((bot, said)), None);
                        self.log(&name, &line);
                    }
                    Err(why) => {
                        c.script = None;
                        self.tell(json!({ "t": "end", "name": name, "why": "crash", "text": format!("the script cannot be read: {why}") }));
                    }
                }
            }
            // From the first look on, blows are kept.
            if let Some(id) = self.characters.get(&name).and_then(|c| c.id)
                && self.driver.session(id).is_some_and(|s| s.is_in_game() && s.game().record.blows.is_none())
                && let Some(s) = self.driver.session_mut(id)
            {
                s.record_mut().blows.get_or_insert_default();
            }
        }
        while let Some(i) = self.leaving.iter().position(|(id, until)| now > *until || !self.driver.session(*id).is_some_and(Session::is_in_game)) {
            self.driver.remove(self.leaving.remove(i).0);
        }
        for (slug, u) in &self.users {
            let Some(notes) = u.bus.changed_notes() else { continue };
            let all = Value::Object(notes.iter().map(|(k, v)| (k.clone(), to_json(v))).collect());
            let new = u.notes.with_extension("tmp");
            if let Err(e) = fs::write(&new, all.to_string()).and_then(|()| fs::rename(&new, &u.notes)) {
                eprintln!("notes of {slug}: {e}");
            }
        }
        if self.beaten.elapsed() >= BEAT {
            self.beaten = now;
            let of = |(name, c): (&String, &Character)| {
                let running = c.own.as_ref().is_some_and(|(bot, _)| *bot.status() == Status::Running);
                json!({ "name": name, "there": self.session(name).is_some(), "running": running, "held": c.hand.is_some(), "doing": c.doing() })
            };
            let all: Vec<_> = self.characters.iter().map(of).collect();
            self.tell(json!({ "t": "beat", "characters": all }));
        }
    }

    /// Lets people in, and does what they ask.
    fn talk(&mut self) {
        let mut new = Vec::new();
        let doors = [(None, &self.door)].into_iter().chain(self.users.iter().map(|(n, u)| (Some(n.clone()), &u.door)));
        for (user, door) in doors {
            while let Ok((stream, _)) = door.accept() {
                if stream.set_nonblocking(true).is_ok() {
                    new.push(Peer { stream, input: Vec::new(), output: Vec::new(), user: user.clone(), listens: false, gone: false });
                }
            }
        }
        for peer in new {
            self.count += 1;
            self.peers.insert(self.count, peer);
        }
        let numbers: Vec<_> = self.peers.keys().copied().collect();
        for number in numbers {
            let Some(peer) = self.peers.get_mut(&number) else { continue };
            let (lines, user) = (peer.exchange(), peer.user.clone());
            for line in lines {
                let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
                match &user {
                    Some(user) => self.ask(number, user, &m),
                    None => {
                        if let Err(e) = self.order(number, &m) {
                            self.reply(number, &json!({ "t": "error", "id": m["id"], "text": e.to_string() }));
                        }
                    }
                }
            }
        }
        // Whatever an agent that left still had running ends, and its characters are free again.
        let gone: Vec<_> = self.peers.iter().filter(|(_, p)| p.gone).map(|(&n, _)| n).collect();
        for number in gone {
            let left = self.peers.remove(&number);
            if left.is_some_and(|p| p.listens) {
                for c in self.characters.values_mut() {
                    (c.script, c.own) = (None, None);
                }
            }
            for c in self.characters.values_mut() {
                if let Some(hand) = &mut c.hand && hand.jobs.iter().any(|j| j.peer == number) {
                    hand.jobs.retain(|j| j.peer != number);
                    if hand.jobs.is_empty() {
                        let _ = hand.bot.stop();
                    }
                }
            }
        }
    }
}

/// Ends the process when a script hangs it, and leaves a note about whose it was. Whatever started the
/// process starts it again.
fn watch(pulse: Pulse, note: PathBuf) -> Result {
    thread::Builder::new().name("watchdog".into()).spawn(move || loop {
        thread::sleep(Duration::from_secs(1));
        let Ok(p) = pulse.lock() else { continue };
        if p.0.elapsed() > HUNG {
            eprintln!("hung by the script of {:?}", p.1);
            let _ = fs::write(&note, &p.1);
            std::process::abort();
        }
    })?;
    Ok(())
}

/// Runs until told to quit.
pub fn run(world: &World, files: &Files, mut driver: Driver, dir: &str, guide: &str) -> Result {
    let (dir, note) = (PathBuf::from(dir), Path::new(dir).join("froze"));
    fs::create_dir_all(&dir)?;
    let froze = fs::read_to_string(&note).ok().filter(|n| !n.is_empty());
    let _ = fs::remove_file(&note);
    driver.gather(GATHER);
    let pulse = Arc::new(Mutex::new((Instant::now(), String::new())));
    watch(pulse.clone(), note)?;
    let mut host = Host {
        world: world.clone(),
        files: files.clone(),
        driver,
        shared: Rc::new(Shared::new(rules().clone())),
        guide: fs::read_to_string(guide).map_err(|e| format!("{guide}: {e}"))?,
        door: listen(&dir.join("control.sock"))?,
        dir,
        users: BTreeMap::new(),
        characters: BTreeMap::new(),
        ids: BTreeMap::new(),
        leaving: Vec::new(),
        peers: BTreeMap::new(),
        count: 0,
        froze,
        pulse,
        beaten: Instant::now(),
        quit: None,
    };
    loop {
        host.turn(Duration::from_millis(30))?;
        host.talk();
        host.tend();
        if let Some(until) = host.quit
            && (Instant::now() > until || !host.characters.keys().any(|n| host.session(n).is_some()))
        {
            return Ok(());
        }
    }
}

/// Connects standard input and output to a socket. When the host starts again, so does this: what was open
/// is refused, and the next request goes to the new one.
pub fn relay(at: &str) -> Result {
    let connect = || UnixStream::connect(at);
    let socket = Arc::new(Mutex::new(Some(connect().map_err(|e| format!("{at}: {e}"))?)));
    // What was asked and has no answer yet: the ids, as JSON.
    let open = Arc::new(Mutex::new(Vec::<Value>::new()));
    let over = Arc::new(AtomicBool::new(false));
    let refuse = |id: &Value| println!("{}", answer(id, Err("the game's client just started again. Your characters are back in a moment: try again then".into())));
    thread::Builder::new().name("input".into()).spawn({
        let (socket, open, over) = (socket.clone(), open.clone(), over.clone());
        move || {
            for line in std::io::stdin().lines().map_while(io::Result::ok).filter(|l| !l.trim().is_empty()) {
                let id = serde_json::from_str::<Value>(&line).ok().filter(|m| m.get("method").is_some()).and_then(|m| m.get("id").cloned());
                let mut socket = socket.lock().unwrap();
                if let Some(id) = &id {
                    open.lock().unwrap().push(id.clone());
                }
                let sent = socket.as_mut().is_some_and(|s| s.write_all(line.as_bytes()).and_then(|()| s.write_all(b"\n")).is_ok());
                // One that broke just now is noticed by whoever reads from it, who refuses all that is open.
                if !sent && socket.is_none() && let Some(id) = &id {
                    open.lock().unwrap().retain(|o| o != id);
                    refuse(id);
                }
            }
            over.store(true, Ordering::SeqCst);
            // What was asked last may still be answered.
            if let Some(s) = socket.lock().unwrap().as_ref() {
                let _ = s.shutdown(std::net::Shutdown::Write);
            }
        }
    })?;
    loop {
        let reader = socket.lock().unwrap().as_ref().and_then(|s| s.try_clone().ok());
        for line in reader.into_iter().flat_map(|r| io::BufReader::new(r).lines()).map_while(io::Result::ok) {
            if let Some(id) = serde_json::from_str::<Value>(&line).ok().and_then(|m| m.get("id").cloned()) {
                open.lock().unwrap().retain(|o| *o != id);
            }
            println!("{line}");
        }
        *socket.lock().unwrap() = None;
        open.lock().unwrap().drain(..).for_each(|id| refuse(&id));
        while !over.load(Ordering::SeqCst) {
            if let Ok(s) = connect() {
                *socket.lock().unwrap() = Some(s);
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }
        if over.load(Ordering::SeqCst) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_survive_json() {
        for text in ["null", "true", "5", "2.5", "\"a\"", "[1,2,[3]]", "{\"a\":{\"b\":[1]}}"] {
            let value: Value = serde_json::from_str(text).unwrap();
            assert_eq!(to_json(&from_json(&value)), value);
        }
    }

    #[test]
    fn guide_has_parts() {
        let all = "Intro\n\n## One\na\n### Inner\nb\n## Two\nc withdraw";
        assert!(guide(all, None, None).contains("Intro") && guide(all, None, None).contains("- Inner"));
        assert_eq!(guide(all, Some("one"), None), "## One\na\n### Inner\nb");
        assert_eq!(guide(all, Some("inn"), None), "### Inner\nb");
        assert_eq!(guide(all, None, Some("WITHDRAW")), "c withdraw");
    }
}
