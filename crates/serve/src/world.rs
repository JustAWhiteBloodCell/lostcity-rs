//! Starts a world with everything that belongs to it, and ends it.

use crate::{
    Error, Options, Result, Role,
    clerk::{Clerk, first_content},
    db::Db,
    files::Saves,
    key::Key,
    metrics::Metrics,
    net::{self, Net},
    runner::{self, ToWorld},
    service::bind,
    services, shared_services,
    setup::{self, Setup},
    stopped,
    web::{self, Site},
};
use lc_server::{config::Config, home::Home, orders::Relay};
use std::{
    path::Path,
    sync::{Arc, mpsc::channel},
    time::Duration,
};
use tokio::{net::TcpListener, sync::{Notify, mpsc, oneshot}, task::JoinHandle, time::{sleep, timeout}};

/// The servers that worlds share.
const SHARED: [Role; 3] = [Role::Login, Role::Friend, Role::Logger];

/// How long the other servers get for the last words of the world.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// Why a world is not there.
#[derive(Debug)]
pub enum Failure {
    /// It never started. Other settings may help.
    Start(Error),
    Broke(Error),
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Start(e) | Failure::Broke(e) => e,
        }
    }
}

/// Tasks that end with what started them.
struct Tasks(Vec<JoinHandle<()>>);
impl Tasks {
    fn add(&mut self, name: &'static str, task: impl Future<Output = Result> + Send + 'static) {
        self.0.push(tokio::spawn(async move {
            if let Err(e) = task.await {
                eprintln!("The {name} ended: {e}");
            }
        }));
    }
}
impl Drop for Tasks {
    fn drop(&mut self) {
        self.0.iter().for_each(JoinHandle::abort);
    }
}

/// Runs the world until it is shut down, from inside or by a signal.
pub async fn run(engine: &Path, options: Options) -> std::result::Result<(), Failure> {
    let mut tasks = Tasks(Vec::new());
    let ended = start(engine, options, &mut tasks).await.map_err(Failure::Start)?;
    match ended.await {
        Ok(true) => Ok(()),
        _ => Err(Failure::Broke("The world ended by an error.".into())),
    }
}

/// Has the settings say that the world uses servers of its own, that nobody else can reach or needs to know of.
async fn private_services(config: &mut Config, engine: &Path) -> Result<(Db, Vec<(Role, TcpListener)>)> {
    let db = Db::in_memory(engine).await?;
    let mut listeners = Vec::new();
    for role in SHARED {
        listeners.push((role, TcpListener::bind("127.0.0.1:0").await?));
    }
    let port = |i: usize| listeners[i].1.local_addr().map(|a| a.port());
    (config.login_port, config.friend_port, config.logger_port) = (port(0)?, port(1)?, port(2)?);
    for host in [&mut config.login_host, &mut config.friend_host, &mut config.logger_host] {
        *host = "127.0.0.1".into();
    }
    (config.login, config.friend, config.logger, config.registration) = (true, true, true, false);
    Ok((db, listeners))
}

/// Starts everything. What comes back tells, at the end, whether all went well.
async fn start(engine: &Path, options: Options, tasks: &mut Tasks) -> Result<impl Future<Output = Result<bool>> + use<>> {
    let mut config = Config::load(engine)?;
    config.web_port = options.web_port.unwrap_or(config.web_port);
    config.port = options.port.unwrap_or(config.port);
    let private = if options.ephemeral {
        // Another world, and the servers that it shares, may well run by the same settings.
        config.management_port = 0;
        Some(private_services(&mut config, engine).await?)
    } else {
        None
    };
    let home = Arc::new(Home::new(engine, &config.content));
    let key = Key::load(&engine.join("data/config/private.pem"))?;
    // It takes a moment to load everything, and all ports should be free before that.
    let game = bind(config.port).await?;
    let site = bind(config.web_port).await?;
    let management = bind(config.management_port).await?;
    for (port, listener) in [(&mut config.port, &game), (&mut config.web_port, &site), (&mut config.management_port, &management)] {
        *port = listener.local_addr()?.port();
    }
    let config = Arc::new(config);

    if let Some((db, listeners)) = private {
        // Nobody can steal these passwords, so checking them need not be hard.
        let servers = services(config.clone(), db, Saves::in_memory(), 4, listeners);
        tasks.add("servers", async move {
            servers.await;
            Ok(())
        });
    } else if config.easy {
        let (config, engine) = (config.clone(), engine.to_owned());
        // This only ends when something is wrong.
        let (sender, failed) = oneshot::channel();
        tasks.add("servers", async move {
            let _ = sender.send(shared_services(config, &engine, &SHARED).await);
            Ok(())
        });
        if let Ok(Ok(Err(e))) = timeout(Duration::from_secs(1), failed).await {
            return Err(e);
        }
    }

    println!("Starting the world");
    let (world, files) = {
        let (home, config) = (home.clone(), config.clone());
        tokio::task::spawn_blocking(move || -> Result<_> {
            let content = first_content(&home, &config)?;
            Ok((home.world(config, &content)?, content.files))
        })
        .await??
    };

    let (to_world, messages) = channel();
    let (to_clerk, orders) = mpsc::unbounded_channel();
    let metrics = Arc::new(Metrics::new(config.node));
    let net = Net::new(config.clone(), files, key, metrics.clone(), to_world.clone());
    let site_of = Site::new(net.clone(), engine.into(), home.paths.content.clone())?;
    let clerk = Clerk::new(config.clone(), home.clone(), to_world.clone(), metrics.clone(), {
        let net = net.clone();
        move |content| net.set_files(&content.files)
    });
    net.set_clerk(Some(clerk.clone()));
    let clerk = tokio::spawn(clerk.run(orders));

    let setup = Arc::new(Setup { engine: engine.into(), metrics: Some(metrics.clone()), start_error: None, start: Notify::new() });
    tasks.add("game port", net::listen(net.clone(), game));
    tasks.add("website", web::listen(site_of, site));
    tasks.add("setup page", setup::listen(setup, management));
    tasks.add("signals", {
        let world = to_world.clone();
        async move {
            stopped().await;
            let _ = world.send(ToWorld::Relay(Relay::Shutdown { ticks: 0 }));
            Ok(())
        }
    });

    let (sender, ended) = oneshot::channel();
    std::thread::Builder::new().name("world".into()).spawn(move || {
        let _ = sender.send(runner::run(world, &messages, &to_clerk, &metrics));
    })?;
    let port = if config.web_port == 80 { String::new() } else { format!(":{}", config.web_port) };
    println!("World ready: visit http://localhost{port}/rs2.cgi");
    if options.ephemeral {
        println!("The game is on port {}, its numbers on port {}. Everything is forgotten when this ends.", config.port, config.management_port);
    }
    Ok(async move {
        let well = ended.await.unwrap_or(false);
        // It has nothing more to do once the world is gone, but may not be done yet.
        let _ = clerk.await;
        net.set_clerk(None);
        sleep(LAST_WORDS).await;
        Ok(well)
    })
}

/// Lets somebody change the settings first, and then runs the world. If it does not start, they get to change them again.
pub async fn set_up(engine: &Path) -> Result {
    let mut start_error = None;
    loop {
        let port = Config::load(engine).map_or(Config::default().management_port, |c| c.management_port);
        let listener = bind(port).await?;
        match &start_error {
            None => println!("Continue at http://localhost:{port}/setup"),
            Some(e) => eprintln!("The world did not start: {e}\nChange its settings at http://localhost:{port}/setup"),
        }
        let setup = Arc::new(Setup { engine: engine.into(), metrics: None, start_error: start_error.take(), start: Notify::new() });
        tokio::select! {
            done = setup::listen(setup.clone(), listener) => return done,
            _ = stopped() => return Ok(()),
            _ = async {
                setup.start.notified().await;
                // So that the page hears that it worked.
                sleep(Duration::from_millis(200)).await;
            } => {}
        }
        match run(engine, Options::default()).await {
            Ok(()) => return Ok(()),
            Err(Failure::Start(e)) => start_error = Some(e.to_string()),
            Err(Failure::Broke(e)) => return Err(e),
        }
    }
}
