//! The game server. It runs the world tick by tick; what happens in that world is written in RuneScript.

pub mod arena;
mod cheats;
mod commands;
pub mod config;
pub mod coord;
mod font;
pub mod ground;
pub mod home;
pub mod info;
mod input;
pub mod inventory;
pub mod map;
mod midi;
pub mod npc;
mod npc_turn;
pub mod op;
pub mod orders;
pub mod player;
mod player_turn;
pub mod queue;
pub mod route;
pub mod save;
pub mod script;
mod search;
pub mod socket;
pub mod stats;
pub mod store;
pub mod trigger;
pub mod types;
mod view;
pub mod vm;
pub mod walker;
pub mod world;

/// Milliseconds since 1970.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
