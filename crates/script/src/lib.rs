//! Plays sessions by Lua scripts, with the functions that rs-sdk has for TypeScript.
//!
//! Every bot has a Lua state of its own. Its script is a coroutine that runs until it waits, and goes
//! on when the server has finished a game tick. See `docs/scripting.md` for what scripts can do.

mod bus;
mod events;
mod fuse;
mod index;
mod journey;
mod native;

pub use bus::{Bus, Data};
pub use index::{Rules, Shared};
pub use native::{BACKPACK, SKILLS, WORN};

use bus::Inbox;
use index::{Kind, Pattern};

use lc_client::{Event, Message, MessageKind, Session};
use mlua::{ChunkMode, Function, HookTriggers, IntoLuaMulti, Lua, LuaOptions, StdLib, Table, VmState};
use fuse::Fuse;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::LazyLock,
    time::Instant,
};

const PRELUDE: &str = include_str!("prelude.lua");
/// Functions of `sdk` and `bot` that load when a script first asks for one of them.
const LIBRARIES: [(&str, &str); 8] = [
    ("tools", include_str!("tools.lua")),
    ("jobs", include_str!("jobs.lua")),
    ("goods", include_str!("goods.lua")),
    ("trade", include_str!("trade.lua")),
    ("fight", include_str!("fight.lua")),
    ("craft", include_str!("craft.lua")),
    ("talk", include_str!("talk.lua")),
    ("events", include_str!("events.lua")),
];
/// Letters of what a script says that it is doing.
const LONGEST: usize = 120;
/// The session, while a script runs.
const SESSION: &str = "session";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Has yet to see the world.
    Waiting,
    Running,
    Done,
    Failed(String),
}

/// What a script has to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Print(String),
    /// What the script is up to now, in its own words, for whoever looks on. Empty for nothing in particular.
    Doing(String),
    /// How code given to [`Bot::eval`] ended: its number, and what it returned or what went wrong.
    Result(u64, Result<String, String>),
    /// The script wants a picture of the screen. Answer with [`Bot::picture`].
    Picture,
}

/// A script that plays one session.
pub struct Bot {
    shared: Rc<Shared>,
    bus: Rc<Bus>,
    /// For scripts that nobody watches.
    fuse: Option<Rc<RefCell<Fuse>>>,
    name: String,
    lua: Lua,
    handle: Function,
    deadline: Rc<Cell<Instant>>,
    inbox: Inbox,
    /// Kinds of events that the script asked for.
    heard: Rc<RefCell<HashSet<String>>>,
    /// Why code was put aside for running too long, until something hears of it.
    late: Rc<RefCell<Option<String>>>,
    tick: u64,
    /// The tick that something in the script waits for. Before it, there is nothing to run.
    wake: u64,
    pictures: Rc<RefCell<VecDeque<String>>>,
    watch: Rc<RefCell<events::Watch>>,
    status: Status,
}

/// Numbers that the original gives to kinds of messages.
fn message_type(kind: MessageKind) -> u8 {
    match kind {
        MessageKind::Game => 0,
        MessageKind::StaffPublic(_) => 1,
        MessageKind::Public => 2,
        MessageKind::PrivateFrom => 3,
        MessageKind::TradeRequest => 4,
        MessageKind::FriendStatus => 5,
        MessageKind::PrivateTo => 6,
        MessageKind::StaffPrivateFrom(_) => 7,
        MessageKind::DuelRequest => 8,
    }
}

/// Whether a line of a trace is about code from here.
fn is_own(place: &str) -> bool {
    place.split_once(':').is_some_and(|(file, _)| file == "?" || file == "prelude" || LIBRARIES.iter().any(|(name, _)| *name == file))
}

/// Leaves out how the error got from Lua to here, which is of no use to who wrote the script.
fn tidy(error: &str) -> String {
    const TRACE: &str = "\nstack traceback:";
    let error = error.trim_start_matches("runtime error: ").trim_start_matches("?:-1: ");
    let end = error.find(TRACE).and_then(|first| Some(first + TRACE.len() + error[first + TRACE.len()..].find(TRACE)?));
    let kept = &error[..end.unwrap_or(error.len())];
    kept.lines().filter(|l| !l.strip_prefix('\t').is_some_and(is_own) && !l.starts_with("\t[C]: in")).collect::<Vec<_>>().join("\n")
}

/// What a source defines at the start of lines, such as `sdk.isBankOpen`.
fn defined(source: &str) -> impl Iterator<Item = &str> {
    let places = source.lines().map(|l| l.strip_prefix("function ").unwrap_or(l)).filter(|l| ["sdk.", "bot.", "bots."].iter().any(|p| l.starts_with(p)));
    places.flat_map(|l| l.split(['=', '(']).next().unwrap_or_default().split(',').map(str::trim))
}

/// The library that has a function.
fn library_of(name: &str) -> Option<&'static str> {
    static HOLDERS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| LIBRARIES.iter().flat_map(|(library, source)| defined(source).map(|n| (n, *library))).collect());
    HOLDERS.get(name).copied()
}

impl Bot {
    /// Gets a script ready, as its file name and contents. Without one, the bot waits for code from
    /// [`Bot::eval`]. `name` is what other bots know it by. `output` may not use the bot.
    pub fn new(shared: Rc<Shared>, name: &str, script: Option<(&str, &str)>, output: impl Fn(Output) + 'static) -> Result<Self, String> {
        let bus = shared.bus.clone();
        Self::join(shared, bus, name, script, false, output)
    }

    /// The same, but it only hears of the bots that have the same bus. With `alone`, nobody is there to
    /// look after the script: it gets out of the tutorial first, and [`Bot::blown`] tells when it is stuck.
    pub fn join(shared: Rc<Shared>, bus: Rc<Bus>, name: &str, script: Option<(&str, &str)>, alone: bool, output: impl Fn(Output) + 'static) -> Result<Self, String> {
        let inbox = bus.join(name).ok_or_else(|| format!("there is a bot called {name} already"))?;
        Self::build(shared, bus.clone(), name, inbox, script, alone, output).map_err(|e| {
            bus.leave(name);
            tidy(&e.to_string())
        })
    }

    fn build(shared: Rc<Shared>, bus: Rc<Bus>, name: &str, inbox: Inbox, script: Option<(&str, &str)>, alone: bool, output: impl Fn(Output) + 'static) -> mlua::Result<Self> {
        // Scripts can come from anyone, so they get no files, processes or native code.
        let lua = Lua::new_with(StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH, LuaOptions::default())?;
        for reader in ["dofile", "loadfile"] {
            lua.globals().set(reader, mlua::Nil)?;
        }
        lua.set_memory_limit(shared.rules.memory)?;
        let deadline = Rc::new(Cell::new(Instant::now()));
        let late: Rc<RefCell<Option<String>>> = Rc::default();
        let (limit, noted) = (deadline.clone(), late.clone());
        lua.set_global_hook(HookTriggers::new().every_nth_instruction(100_000), move |_, debug| {
            if Instant::now() < limit.get() {
                return Ok(VmState::Continue);
            }
            // The script could catch an error and go on, but not being put aside. That does not work
            // inside of functions like string.gsub, which an error does end.
            let mut noted = noted.borrow_mut();
            if noted.is_some() {
                *noted = None;
                return Err(mlua::Error::runtime("ran for too long without waiting"));
            }
            let place = debug.source().short_src.map(|s| s.into_owned()).unwrap_or_default();
            *noted = Some(format!("{place}:{}: ran for too long without waiting", debug.current_line().unwrap_or(0)));
            Ok(VmState::Yield)
        })?;
        let native = native::functions(&lua, &shared, &bus, name, inbox.clone())?;
        let heard: Rc<RefCell<HashSet<String>>> = Rc::default();
        let hear = heard.clone();
        native.set("listen", lua.create_function(move |_, event: String| Ok(hear.borrow_mut().insert(event)))?)?;
        native::remember(&lua, &shared);
        let fuse: Option<Rc<RefCell<Fuse>>> = alone.then(Rc::default);
        if let Some(fuse) = fuse.clone() {
            native.set("failed", lua.create_function(move |lua, (job, why): (String, String)| {
                native::with(lua, |s| { fuse.borrow_mut().failed(s, &job, &why); Ok(()) })
            })?)?;
        }
        let patience = shared.rules.patience;
        let (start, put_aside) = (deadline.clone(), late.clone());
        // Why the script that ran last was put aside. Whatever runs next gets the full time.
        native.set("late", lua.create_function(move |_, (): ()| {
            let why = put_aside.borrow_mut().take();
            if why.is_some() {
                start.set(Instant::now() + patience);
            }
            Ok(why)
        })?)?;
        let watch: Rc<RefCell<events::Watch>> = Rc::default();
        let w = watch.clone();
        native.set("trouble", lua.create_function(move |_, (): ()| Ok(w.borrow().now.map_or((None, None), |(name, about)| (Some(name), Some(about)))))?)?;
        let w = watch.clone();
        native.set("ignore", lua.create_function(move |_, (name, about, ticks): (String, i64, u64)| { w.borrow_mut().ignore(name, about, ticks); Ok(()) })?)?;
        let w = watch.clone();
        native.set("watch", lua.create_function(move |_, on: bool| { w.borrow_mut().off = !on; Ok(()) })?)?;
        let output = Rc::new(output);
        let print = output.clone();
        native.set("print", lua.create_function(move |_, line: String| {
            print(Output::Print(line));
            Ok(())
        })?)?;
        let doing = output.clone();
        native.set("doing", lua.create_function(move |_, what: String| {
            let what = what.split_whitespace().collect::<Vec<_>>().join(" ");
            doing(Output::Doing(what.chars().filter(|c| !c.is_control()).take(LONGEST).collect()));
            Ok(())
        })?)?;
        let (picture, pictures) = (output.clone(), Rc::new(RefCell::new(VecDeque::new())));
        native.set("askPicture", lua.create_function(move |_, (): ()| { picture(Output::Picture); Ok(()) })?)?;
        let ready = pictures.clone();
        native.set("picture", lua.create_function(move |_, (): ()| Ok(ready.borrow_mut().pop_front()))?)?;
        native.set("result", lua.create_function(move |_, (id, ok, text): (u64, bool, String)| {
            output(Output::Result(id, if ok { Ok(text) } else { Err(tidy(&text)) }));
            Ok(())
        })?)?;
        let main = script.map(|(file, source)| lua.load(source).set_name(format!("@{file}")).set_mode(ChunkMode::Text).into_function()).transpose()?;
        let prelude = shared.chunk(&lua, "prelude", PRELUDE)?;
        native.set("holder", lua.create_function(|_, name: String| Ok(library_of(&name)))?)?;
        let libraries = shared.clone();
        native.set("library", lua.create_function(move |lua, name: String| {
            let (name, source) = LIBRARIES.iter().find(|(n, _)| *n == name).ok_or_else(|| mlua::Error::runtime("no such library"))?;
            libraries.chunk(lua, name, source)
        })?)?;
        let handle = prelude.call((native, main))?;
        // Making all this leaves garbage behind.
        lua.gc_collect()?;
        Ok(Bot { shared, bus, fuse, name: name.to_owned(), lua, handle, deadline, inbox, heard, pictures, watch, late, tick: 0, wake: 0, status: Status::Waiting })
    }

    /// Hands over a picture that the script asked for, as where it is or why there is none.
    pub fn picture(&self, at: String) {
        self.pictures.borrow_mut().push_back(at);
    }

    /// Why the script should be stopped, if it keeps failing at the same thing.
    pub fn blown(&self) -> Option<String> {
        self.fuse.as_ref()?.borrow().blown.clone()
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Tells the script what happened. It runs on every [`Event::Tick`], and for events that it asked
    /// to hear of. Drain the events of a session here as they come.
    pub fn handle(&mut self, session: &mut Session, event: &Event) {
        if self.status == Status::Waiting {
            let game = session.game();
            if *event != Event::Tick || game.scene.is_none() || game.me.appearance.is_none() {
                return;
            }
            self.status = Status::Running;
            session.hurry = true;
            // Whoever comes to look wants to know what was said before.
            if self.fuse.is_none() {
                let past: Vec<_> = session.game().messages.iter().cloned().collect();
                for m in &past {
                    let told = self.message(m).and_then(|m| self.call(session, ("past", 0, m)));
                    if told.is_err() {
                        break;
                    }
                }
            }
        }
        if self.status != Status::Running {
            return;
        }
        let hears = |kind: &str| self.heard.borrow().contains(kind);
        let tick = self.tick;
        let result = match event {
            Event::Tick => {
                self.tick += 1;
                // The map is on its way, after a teleport for one. Until it is there, a script would find nothing around it.
                if session.game().is_loading() {
                    return;
                }
                let mail = !self.inbox.borrow().is_empty();
                let trouble = self.watch.borrow_mut().look(session.game(), self.tick);
                if self.tick < self.wake && !mail && !trouble {
                    return;
                }
                self.call(session, ("tick", self.tick, mail))
            }
            Event::Message(m) => self.message(m).and_then(|m| self.call(session, ("chat", tick, m))),
            Event::Stat(skill) if hears("stat") => self.call(session, ("stat", tick, *skill)),
            Event::Inventory(component) if hears("inventory") => self.call(session, ("inventory", tick, *component)),
            Event::Interfaces if hears("interfaces") => self.call(session, ("interfaces", tick)),
            Event::SceneReady if hears("scene") => self.call(session, ("scene", tick)),
            _ => return,
        };
        match result {
            Ok((true, wake)) => self.wake = wake,
            Ok((false, _)) => self.status = Status::Done,
            Err(e) => self.status = Status::Failed(tidy(&e.to_string())),
        }
    }

    /// Runs some code in the script's world from the next tick on, next to what is running. The result
    /// comes out under the given number.
    pub fn eval(&mut self, id: u64, code: &str) -> Result<(), String> {
        if !matches!(self.status, Status::Waiting | Status::Running) {
            return Err("the script has ended".into());
        }
        // An expression shows its value.
        let load = |code: &str| self.lua.load(code).set_name("=eval").set_mode(ChunkMode::Text).into_function();
        let code = load(&format!("return {code}")).or_else(|_| load(code)).map_err(|e| e.to_string())?;
        (_, self.wake) = self.handle.call::<(bool, u64)>(("eval", self.tick, id, code)).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Stops everything that runs, and leaves what the script made.
    pub fn stop(&mut self) -> Result<(), String> {
        (_, self.wake) = self.handle.call::<(bool, u64)>(("stop", self.tick)).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn message(&self, m: &Message) -> mlua::Result<Table> {
        let table = self.lua.create_table()?;
        table.set("type", message_type(m.kind))?;
        table.set("text", m.text.as_str())?;
        table.set("sender", m.sender.as_str())?;
        table.set("fromSelf", m.kind == MessageKind::PrivateTo)?;
        Ok(table)
    }

    /// Returns whether the script goes on, and from which tick.
    fn call(&self, session: &mut Session, what: impl IntoLuaMulti) -> mlua::Result<(bool, u64)> {
        self.deadline.set(Instant::now() + self.shared.rules.patience);
        // A mistake in here must not end the other bots of the process.
        let next = catch_unwind(AssertUnwindSafe(|| self.lua.scope(|scope| {
            self.lua.set_named_registry_value(SESSION, scope.create_any_userdata_ref_mut(session)?)?;
            self.handle.call(what)
        })));
        let next = next.unwrap_or_else(|_| Err(mlua::Error::runtime("a mistake in the client itself, see its output")))?;
        // Code in a coroutine of the script's own, which knows nothing of that.
        match self.late.take() {
            Some(why) => Err(mlua::Error::runtime(why)),
            None => Ok(next),
        }
    }
}

/// Why some code cannot be a script, if so. Does not run it.
pub fn check(file: &str, code: &str) -> Result<(), String> {
    Lua::new().load(code).set_name(format!("@{file}")).set_mode(ChunkMode::Text).into_function().map(drop).map_err(|e| tidy(&e.to_string()).trim_start_matches("syntax error: ").to_owned())
}

impl Drop for Bot {
    fn drop(&mut self) {
        self.bus.leave(&self.name);
    }
}

#[cfg(test)]
mod tests;
