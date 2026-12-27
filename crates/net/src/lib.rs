//! Connects sessions to a world: one thread and one poll drive any number of them.

mod driver;
mod fetch;

pub use driver::{Driver, Link, Policy, SessionId};
pub use fetch::{FetchError, Files, OnDemand, load_archive, load_assets, load_checksums, load_public};

/// Where a world listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct World {
    pub host: String,
    pub web_port: u16,
    pub game_port: u16,
}
