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
use tokio::net::TcpListener;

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

/// What to do differently from what the settings say, for this once.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Keeps accounts, saves and logs in memory only, starting with none. The world then has its own login, friend and
    /// logger servers, and anybody can log in with a new name.
    pub ephemeral: bool,
    /// Other ports for the website and the game. With 0, the system finds a free one.
    pub web_port: Option<u16>,
    pub port: Option<u16>,
}

/// Runs a part of the server until it is told to stop. `engine` is the folder of the original server, with the
/// content that it built, its settings and its saves. The options are for a world.
pub fn serve(engine: &Path, role: Role, options: Options) -> Result {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let done = runtime.block_on(async {
        match role {
            Role::World => world::run(engine, options).await.map_err(world::Failure::into),
            Role::Setup => world::set_up(engine).await,
            Role::Migrate => db::prepare(&Config::load(engine)?, engine).await.map(|_| println!("The database is up to date")),
            Role::Login | Role::Friend | Role::Logger => {
                let config = Arc::new(Config::load(engine)?);
                let only = [role];
                tokio::select! {
                    done = shared_services(config, engine, &only) => done,
                    _ = stopped() => Ok(()),
                }
            }
        }
    });
    // Whatever still waits for something is not worth waiting for.
    runtime.shutdown_background();
    done
}

/// Runs servers that keep what worlds share, each on its port.
async fn shared_services(config: Arc<Config>, engine: &Path, wanted: &[Role]) -> Result {
    let db = open_db(&config, engine).await?;
    let mut listeners = Vec::new();
    for &role in wanted {
        let port = match role {
            Role::Login => config.login_port,
            Role::Friend => config.friend_port,
            _ => config.logger_port,
        };
        listeners.push((role, service::bind(port).await?));
    }
    services(config, db, files::Saves::new(engine), PASSWORD_COST, listeners).await;
    Ok(())
}

/// What the original takes for passwords. One more means twice the work.
const PASSWORD_COST: u32 = 10;

async fn services(config: Arc<Config>, db: db::Db, saves: files::Saves, cost: u32, listeners: Vec<(Role, TcpListener)>) {
    let db = Arc::new(db);
    let mut saves = Some(saves);
    let mut running = tokio::task::JoinSet::new();
    for (role, listener) in listeners {
        match role {
            Role::Login => {
                if let Some(saves) = saves.take() {
                    running.spawn(service::run(login::Login::new(config.clone(), db.clone(), saves, cost), listener));
                }
            }
            Role::Friend => drop(running.spawn(service::run(friend::Friend::new(&config, db.clone()), listener))),
            _ => drop(running.spawn(service::run(logger::Logger::new(db.clone()), listener))),
        }
    }
    running.join_all().await;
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
