//! A server for the Model Context Protocol: JSON-RPC messages, one per line, on standard input and
//! output. It lets agents play, and work on scripts while these run.

use crate::{
    Result,
    fleet::Fleet,
    shot::{Studio, png},
};

use lc_net::{Driver, Files, SessionId, World};
use lc_script::{Output, Status};
use lc_view::{HEIGHT, WIDTH};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, Write, stdin, stdout},
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
    time::{Duration, Instant},
};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const GUIDE: &str = include_str!("../../../docs/scripting.md");
/// Lines to remember of what each bot printed.
const LOG: usize = 1000;
const LOGIN: Duration = Duration::from_secs(30);

type Answer = std::result::Result<Value, String>;

/// A request that takes time.
struct Pending {
    request: Value,
    until: Instant,
    /// Number of the code whose result is the answer. Without one, it is that the bot is in the game.
    code: Option<u64>,
}

struct Desk {
    fleet: Fleet,
    world: World,
    files: Files,
    /// Draws the game. Made for the first picture.
    studios: HashMap<SessionId, Studio>,
    logs: HashMap<SessionId, VecDeque<String>>,
    pending: HashMap<SessionId, Vec<Pending>>,
    /// Numbers for pieces of code.
    count: u64,
}

fn send(message: &Value) -> Result {
    let mut out = stdout().lock();
    writeln!(out, "{message}")?;
    Ok(out.flush()?)
}

fn text(text: impl Into<String>) -> Value {
    json!([{ "type": "text", "text": text.into() }])
}

/// What a tool did, or why it did not. Agents get to see the latter, so it is not an error of the
/// protocol.
fn answer(request: &Value, answer: Answer) -> Result {
    let (content, failed) = match answer {
        Ok(content) => (content, false),
        Err(why) => (text(why), true),
    };
    send(&json!({ "jsonrpc": "2.0", "id": request, "result": { "content": content, "isError": failed } }))
}

fn tools() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({ "name": name, "description": description, "inputSchema": { "type": "object", "properties": properties, "required": required } })
    };
    let bot = json!({ "type": "string", "description": "Name of the character" });
    json!([
        tool("scripting_guide", "How to write Lua scripts that play the game, with every function. Read this before writing any.", json!({}), &[]),
        tool("start_bot", "Logs a character in, ready to run Lua. Answers when it is in the game.", json!({ "bot": bot }), &["bot"]),
        tool("list_bots", "Every bot, with where it is and how it is doing.", json!({}), &[]),
        tool(
            "run_lua",
            "Runs Lua in a bot, next to what already runs there, and answers with what it returns. Globals stay for later calls. \
             When it takes longer than the timeout it carries on, and its result goes to the log.",
            json!({ "bot": bot, "code": { "type": "string" }, "timeout_ms": { "type": "integer", "description": "30000 if left out" } }),
            &["bot", "code"]
        ),
        tool("read_log", "What a bot printed, oldest first, with results that came late. Reading removes it.", json!({ "bot": bot }), &["bot"]),
        tool("stop_scripts", "Stops everything that runs in a bot. It stays in the game.", json!({ "bot": bot }), &["bot"]),
        tool("screenshot", "A picture of what a player would see.", json!({ "bot": bot }), &["bot"]),
        tool("stop_bot", "Logs a character out.", json!({ "bot": bot }), &["bot"]),
    ])
}

impl Desk {
    /// Handles a message. Requests have an id, and get a response to it now or later.
    fn receive(&mut self, line: &str) -> Result {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return send(&json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "not JSON" } }));
        };
        let Some(id) = message.get("id").filter(|_| message.get("method").is_some()) else { return Ok(()) };
        let result = match message["method"].as_str().unwrap_or_default() {
            "initialize" => {
                let asked = message["params"]["protocolVersion"].as_str();
                let version = VERSIONS.into_iter().find(|v| Some(*v) == asked).unwrap_or(VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "lostcity", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "Plays characters in a RuneScape world of 2004 by Lua. Start with scripting_guide, then start_bot and run_lua.",
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => {
                let params = &message["params"];
                return match self.call(id, params["name"].as_str().unwrap_or_default(), &params["arguments"]) {
                    Ok(Some(content)) => answer(id, Ok(content)),
                    Ok(None) => Ok(()),
                    Err(why) => answer(id, Err(why.to_string())),
                };
            }
            other => return send(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("no method {other}") } })),
        };
        send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    /// Returns `None` when the answer comes later.
    fn call(&mut self, request: &Value, tool: &str, arguments: &Value) -> Result<Option<Value>> {
        let argument = |name: &str| arguments[name].as_str().ok_or_else(|| format!("{tool} needs '{name}', a string"));
        match tool {
            "scripting_guide" => return Ok(Some(text(GUIDE))),
            "list_bots" => return Ok(Some(text(self.list()))),
            "start_bot" => {
                let name = argument("bot")?;
                if name.is_empty() || name.len() > 12 {
                    return Err("names have 1 to 12 characters".into());
                }
                let id = self.fleet.add(name, None)?;
                self.pending.entry(id).or_default().push(Pending { request: request.clone(), until: Instant::now() + LOGIN, code: None });
                return Ok(None);
            }
            _ => {}
        }
        if !tools().as_array().is_some_and(|t| t.iter().any(|t| t["name"] == tool)) {
            return Err(format!("there is no tool {tool}").into());
        }
        let name = argument("bot")?;
        let id = self.find(name)?;
        let Some(member) = self.fleet.members.get_mut(&id) else { return Err("gone".into()) };
        match tool {
            "run_lua" => {
                self.count += 1;
                member.bot.eval(self.count, argument("code")?)?;
                let timeout = Duration::from_millis(arguments["timeout_ms"].as_u64().unwrap_or(30_000).min(600_000));
                self.pending.entry(id).or_default().push(Pending { request: request.clone(), until: Instant::now() + timeout, code: Some(self.count) });
                Ok(None)
            }
            "read_log" => {
                let lines: Vec<_> = self.logs.entry(id).or_default().drain(..).collect();
                Ok(Some(text(if lines.is_empty() { "(nothing)".into() } else { lines.join("\n") })))
            }
            "stop_scripts" => {
                member.bot.stop()?;
                for p in self.pending.remove(&id).unwrap_or_default() {
                    answer(&p.request, Err("stopped".into()))?;
                }
                Ok(Some(text("stopped")))
            }
            "screenshot" => self.picture(id).map(Some),
            _ => {
                self.dismiss(id, "the bot was stopped")?;
                Ok(Some(text(format!("{name} is logged out"))))
            }
        }
    }

    fn find(&self, name: &str) -> Result<SessionId> {
        self.fleet.members.iter().find(|(_, m)| m.name == name).map(|(&id, _)| id).ok_or_else(|| format!("there is no bot {name}; start_bot makes one").into())
    }

    fn list(&self) -> String {
        let lines = self.fleet.members.iter().map(|(&id, m)| {
            let Some(s) = self.fleet.driver.session(id).filter(|s| s.is_in_game()) else { return format!("{}: logging in", m.name) };
            let (game, (x, z)) = (s.game(), s.game().me.entity.tile());
            format!("{}: at ({x}, {z}) on level {}, {} of {} hitpoints", m.name, game.level, game.stats[3].level, game.stats[3].base)
        });
        let lines: Vec<_> = lines.collect();
        if lines.is_empty() { "no bots".into() } else { lines.join("\n") }
    }

    fn picture(&mut self, id: SessionId) -> Result<Value> {
        let assets = self.fleet.driver.assets().clone();
        if !self.studios.contains_key(&id) {
            self.studios.insert(id, Studio::new(&self.world, &self.files, &self.fleet.driver)?);
        }
        // Only what is drawn needs to be animated.
        self.fleet.driver.animate(id, true);
        self.fleet.turn(Duration::from_millis(50))?;
        let pixels = match (self.studios.get_mut(&id), self.fleet.driver.session_mut(id).filter(|s| s.is_in_game())) {
            (Some(studio), Some(session)) => studio.draw(&assets, |v| v.draw(session).to_vec()),
            _ => Err("not in the game".into()),
        };
        self.fleet.driver.animate(id, false);
        Ok(json!([{ "type": "image", "mimeType": "image/png", "data": base64(&png(WIDTH, HEIGHT, &pixels?)) }]))
    }

    fn dismiss(&mut self, id: SessionId, why: &str) -> Result {
        for p in self.pending.remove(&id).unwrap_or_default() {
            answer(&p.request, Err(why.to_owned()))?;
        }
        self.studios.remove(&id);
        self.logs.remove(&id);
        self.fleet.log_out(&[id])
    }

    /// Lets the game run for a moment, and answers what is ready.
    fn turn(&mut self) -> Result {
        let mut ids = self.fleet.turn(Duration::from_millis(20))?;
        ids.extend(self.pending.iter().filter(|(_, p)| !p.is_empty()).map(|(&id, _)| id));
        ids.sort_unstable();
        ids.dedup();
        let mut lost = Vec::new();
        for id in ids {
            let Some(member) = self.fleet.members.get(&id) else { continue };
            let pending = self.pending.entry(id).or_default();
            let log = self.logs.entry(id).or_default();
            while let Some(output) = member.hear() {
                match output {
                    Output::Print(line) => log.push_back(line),
                    Output::Result(code, result) => match pending.iter().position(|p| p.code == Some(code)) {
                        Some(i) => {
                            let shown = result.map(|r| text(if r.is_empty() { "(no result)".into() } else { r }));
                            answer(&pending.remove(i).request, shown)?;
                        }
                        None => log.push_back(match result { Ok(r) => format!("late result: {r}"), Err(e) => format!("late error: {e}") }),
                    },
                }
            }
            log.drain(..log.len().saturating_sub(LOG));

            let ready = *member.bot.status() == Status::Running;
            let now = Instant::now();
            let mut i = 0;
            while let Some(p) = pending.get(i) {
                let done = match p.code {
                    None if ready => Some(Ok(text(format!("{} is in the game", member.name)))),
                    None if now > p.until => Some(Err("could not log in in time".to_owned())),
                    Some(_) if now > p.until => Some(Ok(text("still running; the result will be in read_log"))),
                    _ => None,
                };
                match done {
                    Some(done) => answer(&pending.remove(i).request, done)?,
                    None => i += 1,
                }
            }
            let why = match member.bot.status() {
                Status::Failed(why) => Some(why.clone()),
                _ => self.fleet.lost(id),
            };
            lost.extend(why.map(|why| (id, why)));
        }
        for (id, why) in lost {
            self.dismiss(id, &why)?;
        }
        Ok(())
    }
}

fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bits = chunk.iter().fold(0, |b, &v| b << 8 | v as u32) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() { DIGITS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn listen() -> Result<Receiver<String>> {
    let (to, lines) = channel();
    thread::Builder::new().name("requests".into()).spawn(move || {
        for line in stdin().lock().lines().map_while(std::result::Result::ok) {
            if to.send(line).is_err() {
                return;
            }
        }
    })?;
    Ok(lines)
}

/// Serves until standard input closes.
pub fn run(world: &World, files: &Files, driver: Driver) -> Result {
    let lines = listen()?;
    let mut desk = Desk {
        fleet: Fleet::new(driver),
        world: world.clone(),
        files: files.clone(),
        studios: HashMap::new(),
        logs: HashMap::new(),
        pending: HashMap::new(),
        count: 0,
    };
    loop {
        match lines.try_recv() {
            Ok(line) => desk.receive(&line)?,
            Err(TryRecvError::Empty) => desk.turn()?,
            Err(TryRecvError::Disconnected) => break,
        }
    }
    let ids: Vec<_> = desk.fleet.members.keys().copied().collect();
    desk.fleet.log_out(&ids)
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_pads() {
        let known = [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")];
        assert!(known.iter().all(|(data, text)| super::base64(data.as_bytes()) == *text));
    }
}
