//! Starts a world with everything that belongs to it, and ends it.

use crate::{
    Error, Result, Role,
    clerk::{Clerk, first_content},
    key::Key,
    metrics::Metrics,
    net::{self, Net},
    runner::{self, ToWorld},
    service::bind,
    services,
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
use tokio::{sync::{Notify, mpsc, oneshot}, task::JoinHandle, time::{sleep, timeout}};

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
pub async fn run(engine: &Path) -> std::result::Result<(), Failure> {
    let mut tasks = Tasks(Vec::new());
    let ended = start(engine, &mut tasks).await.map_err(Failure::Start)?;
    match ended.await {
        Ok(true) => Ok(()),
        _ => Err(Failure::Broke("The world ended by an error.".into())),
    }
}

/// Starts everything. What comes back tells, at the end, whether all went well.
async fn start(engine: &Path, tasks: &mut Tasks) -> Result<impl Future<Output = Result<bool>> + use<>> {
    let config = Arc::new(Config::load(engine)?);
    let home = Arc::new(Home::new(engine, &config.content));
    let key = Key::load(&engine.join("data/config/private.pem"))?;
    // It takes a moment to load everything, and all ports should be free before that.
    let game = bind(config.port).await?;
    let site = bind(config.web_port).await?;
    let management = bind(config.management_port).await?;

    if config.easy {
        let (config, engine) = (config.clone(), engine.to_owned());
        // This only ends when something is wrong.
        let (sender, failed) = oneshot::channel();
        tasks.add("servers", async move {
            let _ = sender.send(services(config, &engine, |role| matches!(role, Role::Login | Role::Friend | Role::Logger)).await);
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
        match run(engine).await {
            Ok(()) => return Ok(()),
            Err(Failure::Start(e)) => start_error = Some(e.to_string()),
            Err(Failure::Broke(e)) => return Err(e),
        }
    }
}
