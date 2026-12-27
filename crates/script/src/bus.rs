//! How scripts in one process talk. They have separate Lua states, so values are copied.

use mlua::{Error, FromLua, IntoLua, Lua, Result, Value};
use std::{
    cell::RefCell,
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
}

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

    pub fn get(&self, key: &str) -> Data {
        self.board.borrow().get(key).cloned().unwrap_or(Data::Nil)
    }

    pub fn set(&self, key: String, value: Data) {
        let mut board = self.board.borrow_mut();
        if value == Data::Nil { board.remove(&key); } else { board.insert(key, value); }
    }
}
