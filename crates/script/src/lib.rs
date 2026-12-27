//! Plays sessions by Lua scripts, with the functions that rs-sdk has for TypeScript.
//!
//! Every bot has a Lua state of its own. Its script is a coroutine that runs until it waits, and goes
//! on when the server has finished a game tick. See `docs/scripting.md` for what scripts can do.

mod bus;
mod index;
mod native;

pub use bus::{Bus, Data};
pub use index::{Ids, Kind, Pattern, Shared};

use lc_client::{Event, Message, MessageKind, Session};
use mlua::{Function, HookTriggers, IntoLuaMulti, Lua, LuaOptions, StdLib, Table, VmState};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

const PRELUDE: &str = include_str!("prelude.lua");
/// The session, while a script runs.
const SESSION: &str = "session";
/// How long a script may run before it waits. Others wait for it.
const PATIENCE: Duration = Duration::from_secs(1);
/// Bytes that one script may use.
const MEMORY: usize = 128 << 20;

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
    /// How code given to [`Bot::eval`] ended: its number, and what it returned or what went wrong.
    Result(u64, Result<String, String>),
}

/// A script that plays one session.
pub struct Bot {
    shared: Rc<Shared>,
    name: String,
    lua: Lua,
    handle: Function,
    deadline: Rc<Cell<Instant>>,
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

/// Leaves out how the error got from Lua to here, which is of no use to who wrote the script.
fn tidy(error: &str) -> String {
    const TRACE: &str = "\nstack traceback:";
    let error = error.trim_start_matches("runtime error: ");
    let end = error.find(TRACE).and_then(|first| Some(first + TRACE.len() + error[first + TRACE.len()..].find(TRACE)?));
    let kept = &error[..end.unwrap_or(error.len())];
    kept.lines().filter(|l| !l.starts_with("\tprelude:") && !l.starts_with("\t[C]: in")).collect::<Vec<_>>().join("\n")
}

impl Bot {
    /// Gets a script ready, as its file name and contents. Without one, the bot waits for code from
    /// [`Bot::eval`]. `name` is what other bots know it by. `output` may not use the bot.
    pub fn new(shared: Rc<Shared>, name: &str, script: Option<(&str, &str)>, output: impl Fn(Output) + 'static) -> Result<Self, String> {
        if !shared.bus.join(name) {
            return Err(format!("there is a bot called {name} already"));
        }
        Self::build(shared.clone(), name, script, output).map_err(|e| {
            shared.bus.leave(name);
            e.to_string()
        })
    }

    fn build(shared: Rc<Shared>, name: &str, script: Option<(&str, &str)>, output: impl Fn(Output) + 'static) -> mlua::Result<Self> {
        // Scripts can come from anyone, so they get no files, processes or native code.
        let lua = Lua::new_with(StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH, LuaOptions::default())?;
        for reader in ["dofile", "loadfile"] {
            lua.globals().set(reader, mlua::Nil)?;
        }
        lua.set_memory_limit(MEMORY)?;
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
        let native = native::functions(&lua, &shared, name)?;
        lua.set_app_data(shared.clone());
        let start = deadline.clone();
        // Why the script that ran last was put aside. Whatever runs next gets the full time.
        native.set("late", lua.create_function(move |_, (): ()| {
            let why = late.borrow_mut().take();
            if why.is_some() {
                start.set(Instant::now() + PATIENCE);
            }
            Ok(why)
        })?)?;
        let output = Rc::new(output);
        let print = output.clone();
        native.set("print", lua.create_function(move |_, line: String| {
            print(Output::Print(line));
            Ok(())
        })?)?;
        native.set("result", lua.create_function(move |_, (id, ok, text): (u64, bool, String)| {
            output(Output::Result(id, if ok { Ok(text) } else { Err(text) }));
            Ok(())
        })?)?;
        let main = script.map(|(file, source)| lua.load(source).set_name(format!("@{file}")).into_function()).transpose()?;
        let handle = lua.load(PRELUDE).set_name("@prelude").call((native, main))?;
        Ok(Bot { shared, name: name.to_owned(), lua, handle, deadline, status: Status::Waiting })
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
        }
        if self.status != Status::Running {
            return;
        }
        let result = match event {
            Event::Tick => self.call(session, "tick"),
            Event::Message(m) => self.message(m).and_then(|m| self.call(session, ("chat", m))),
            Event::Stat(skill) => self.call(session, ("stat", *skill)),
            Event::Inventory(component) => self.call(session, ("inventory", *component)),
            Event::Interfaces => self.call(session, "interfaces"),
            Event::SceneReady => self.call(session, "scene"),
            _ => return,
        };
        match result {
            Ok(true) => {}
            Ok(false) => self.status = Status::Done,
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
        let load = |code: &str| self.lua.load(code).set_name("=eval").into_function();
        let code = load(&format!("return {code}")).or_else(|_| load(code)).map_err(|e| e.to_string())?;
        self.handle.call::<bool>(("eval", id, code)).map(drop).map_err(|e| e.to_string())
    }

    /// Stops everything that runs, and leaves what the script made.
    pub fn stop(&mut self) -> Result<(), String> {
        self.handle.call::<bool>("stop").map(drop).map_err(|e| e.to_string())
    }

    fn message(&self, m: &Message) -> mlua::Result<Table> {
        let table = self.lua.create_table()?;
        table.set("type", message_type(m.kind))?;
        table.set("text", m.text.as_str())?;
        table.set("sender", m.sender.as_str())?;
        table.set("fromSelf", m.kind == MessageKind::PrivateTo)?;
        Ok(table)
    }

    /// Returns whether the script goes on.
    fn call(&self, session: &mut Session, what: impl IntoLuaMulti) -> mlua::Result<bool> {
        self.deadline.set(Instant::now() + PATIENCE);
        self.lua.scope(|scope| {
            self.lua.set_named_registry_value(SESSION, scope.create_any_userdata_ref_mut(session)?)?;
            self.handle.call(what)
        })
    }
}

impl Drop for Bot {
    fn drop(&mut self) {
        self.shared.bus.leave(&self.name);
    }
}

#[cfg(test)]
mod tests;
