//! Everything around the world: connections, accounts, friends, logs, the database and the web.
//!
//! The login, friend and logger servers are apart from the world and talk JSON over WebSockets, in the same words
//! as those of the original. So any of them can be an original one.

pub mod clerk;
pub mod date;
pub mod db;
pub mod demand;
pub mod files;
pub mod friend;
pub mod key;
pub mod link;
pub mod logger;
pub mod login;
pub mod metrics;
pub mod net;
pub mod runner;
pub mod service;
pub mod setup;
pub mod web;
pub mod wire;
pub mod world;

use lc_server::config::Config;
use std::{path::Path, sync::Arc};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T = ()> = std::result::Result<T, Error>;

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes
}

/// A name for something that no two things share.
pub fn uuid() -> String {
    let mut b = random::<16>();
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-")
}

/// Which part of the server a process is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The world itself, with the others if the settings say so.
    World,
    Login,
    Friend,
    Logger,
    /// Only the page to change settings on, until somebody starts the world there.
    Setup,
    /// Makes the tables of the database, or brings them up to date.
    Migrate,
}

/// Runs a part of the server until it is told to stop. `engine` is the folder of the original server, with the
/// content that it built, its settings and its saves.
pub fn serve(engine: &Path, role: Role) -> Result {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let done = runtime.block_on(async {
        match role {
            Role::World => world::run(engine).await.map_err(world::Failure::into),
            Role::Setup => world::set_up(engine).await,
            Role::Migrate => db::prepare(&Config::load(engine)?, engine).await.map(|_| println!("The database is up to date")),
            Role::Login | Role::Friend | Role::Logger => {
                let config = Arc::new(Config::load(engine)?);
                let only = |r| r == role;
                tokio::select! {
                    done = services(config, engine, only) => done,
                    _ = stopped() => Ok(()),
                }
            }
        }
    });
    // Whatever still waits for something is not worth waiting for.
    runtime.shutdown_background();
    done
}

/// Runs the servers that keep what worlds share.
async fn services(config: Arc<Config>, engine: &Path, wanted: impl Fn(Role) -> bool) -> Result {
    let db = Arc::new(open_db(&config, engine).await?);
    let mut running = tokio::task::JoinSet::new();
    if wanted(Role::Login) {
        running.spawn(service::run(login::Login::new(config.clone(), db.clone(), engine), service::bind(config.login_port).await?));
    }
    if wanted(Role::Friend) {
        running.spawn(service::run(friend::Friend::new(&config, db.clone()), service::bind(config.friend_port).await?));
    }
    if wanted(Role::Logger) {
        running.spawn(service::run(logger::Logger::new(db), service::bind(config.logger_port).await?));
    }
    running.join_all().await;
    Ok(())
}

/// The database, ready for use. Only that of SQLite is made and changed without asking, as nobody else has it.
async fn open_db(config: &Config, engine: &Path) -> Result<db::Db> {
    if config.db_backend == "mysql" { db::Db::open(config, engine).await } else { db::prepare(config, engine).await }
}

/// Waits until somebody wants this process to end.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
