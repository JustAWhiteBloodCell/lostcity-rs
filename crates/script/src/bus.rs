//! How scripts in one process talk. They have separate Lua states, so values are copied.

use mlua::{Error, FromLua, IntoLua, Lua, Result, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, VecDeque},
    rc::Rc,
};

/// A value outside of any Lua state.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Vec<u8>),
    Table(Rc<[(Data, Data)]>),
}

const DEEPEST: usize = 16;

impl Data {
    /// About how many bytes it takes.
    pub fn size(&self) -> usize {
        match self {
            Data::Text(text) => text.len() + 16,
            Data::Table(pairs) => 16 + pairs.iter().map(|(k, v)| k.size() + v.size()).sum::<usize>(),
            _ => 16,
        }
    }

    fn copy(value: Value, depth: usize) -> Result<Data> {
        Ok(match value {
            Value::Nil => Data::Nil,
            Value::Boolean(v) => Data::Bool(v),
            Value::Integer(v) => Data::Int(v),
            Value::Number(v) => Data::Float(v),
            Value::String(v) => Data::Text(v.as_bytes().to_vec()),
            Value::Table(_) if depth == DEEPEST => return Err(Error::runtime("tables for other bots cannot be nested this deeply, or in themselves")),
            Value::Table(t) => {
                let pairs = t.pairs::<Value, Value>().map(|p| p.and_then(|(k, v)| Ok((Data::copy(k, depth + 1)?, Data::copy(v, depth + 1)?))));
                Data::Table(pairs.collect::<Result<_>>()?)
            }
            other => return Err(Error::runtime(format!("a {} cannot go to other bots", other.type_name()))),
        })
    }
}

impl FromLua for Data {
    fn from_lua(value: Value, _: &Lua) -> Result<Self> {
        Data::copy(value, 0)
    }
}

impl IntoLua for Data {
    fn into_lua(self, lua: &Lua) -> Result<Value> {
        Ok(match self {
            Data::Nil => Value::Nil,
            Data::Bool(v) => Value::Boolean(v),
            Data::Int(v) => Value::Integer(v),
            Data::Float(v) => Value::Number(v),
            Data::Text(v) => Value::String(lua.create_string(v)?),
            Data::Table(pairs) => {
                let table = lua.create_table_with_capacity(0, pairs.len())?;
                for (k, v) in pairs.iter() {
                    table.raw_set(k.clone(), v.clone())?;
                }
                Value::Table(table)
            }
        })
    }
}

/// Who sent something, and what.
pub type Mail = (Rc<str>, Data);

/// Messages that a bot has not collected. Beyond this many, the oldest go.
const MAILBOX: usize = 1000;

/// Where the messages for one bot wait. It keeps this at hand, as it looks every tick.
pub type Inbox = Rc<RefCell<VecDeque<Mail>>>;

#[derive(Default)]
pub struct Bus {
    boxes: RefCell<BTreeMap<Rc<str>, Inbox>>,
    board: RefCell<HashMap<String, Data>>,
    /// Like the board, but meant to be kept for later by whoever runs the bots.
    notes: RefCell<BTreeMap<String, Data>>,
    changed: Cell<bool>,
    /// Code that the scripts of these bots can load by name.
    library: RefCell<HashMap<String, Rc<str>>>,
}

/// Notes that a group of bots may keep, and how long the name of one may be.
const NOTES: usize = 500;
const NOTE_NAME: usize = 60;

impl Bus {
    /// Returns nothing if there is a bot of that name already.
    pub fn join(&self, name: &str) -> Option<Inbox> {
        let mut boxes = self.boxes.borrow_mut();
        if boxes.contains_key(name) {
            return None;
        }
        let inbox = Inbox::default();
        boxes.insert(name.into(), inbox.clone());
        Some(inbox)
    }

    pub fn leave(&self, name: &str) {
        self.boxes.borrow_mut().remove(name);
    }

    pub fn names(&self) -> Vec<String> {
        self.boxes.borrow().keys().map(|n| n.to_string()).collect()
    }

    /// To one, or to all others. Returns how many get it.
    pub fn send(&self, from: &str, to: Option<&str>, data: &Data) -> usize {
        let boxes = self.boxes.borrow();
        let from: Rc<str> = from.into();
        let put = |inbox: &Inbox| {
            let mut mail = inbox.borrow_mut();
            if mail.len() == MAILBOX {
                mail.pop_front();
            }
            mail.push_back((from.clone(), data.clone()));
        };
        match to {
            Some(name) => boxes.get(name).into_iter().map(put).count(),
            None => boxes.iter().filter(|(name, _)| **name != from).map(|(_, inbox)| put(inbox)).count(),
        }
    }

    pub fn module(&self, name: &str) -> Option<Rc<str>> {
        self.library.borrow().get(name).cloned()
    }

    /// Replaces all of the library. Bots that have loaded something from it keep what they have.
    pub fn stock(&self, modules: HashMap<String, Rc<str>>) {
        *self.library.borrow_mut() = modules;
    }

    pub fn note(&self, key: &str) -> Data {
        self.notes.borrow().get(key).cloned().unwrap_or(Data::Nil)
    }

    pub fn set_note(&self, key: &str, value: Data) -> std::result::Result<(), String> {
        let mut notes = self.notes.borrow_mut();
        if value == Data::Nil {
            notes.remove(key);
        } else if key.is_empty() || key.len() > NOTE_NAME {
            return Err(format!("names of notes have 1 to {NOTE_NAME} letters"));
        } else if notes.len() >= NOTES && !notes.contains_key(key) {
            return Err(format!("there are {NOTES} notes already: set some to nil"));
        } else if value.size() > 64 << 10 {
            return Err("that is too much for a note".into());
        } else {
            notes.insert(key.to_owned(), value);
        }
        self.changed.set(true);
        Ok(())
    }

    /// All notes, if any changed since this was last asked.
    pub fn changed_notes(&self) -> Option<BTreeMap<String, Data>> {
        self.changed.replace(false).then(|| self.notes.borrow().clone())
    }

    /// Notes from earlier.
    pub fn restore_notes(&self, notes: BTreeMap<String, Data>) {
        *self.notes.borrow_mut() = notes;
    }

    pub fn get(&self, key: &str) -> Data {
        self.board.borrow().get(key).cloned().unwrap_or(Data::Nil)
    }

    pub fn set(&self, key: String, value: Data) {
        let mut board = self.board.borrow_mut();
        if value == Data::Nil { board.remove(&key); } else { board.insert(key, value); }
    }
}
