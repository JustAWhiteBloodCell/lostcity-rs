//! `lc`: drives the client without a display, to check it against a running world and to measure it.

mod check;
mod shot;
mod swarm;

use lc_client::{Credentials, Options};
use lc_net::{Driver, Files, Policy, World};
use std::{error::Error, process::ExitCode, sync::{Arc, OnceLock}};

pub type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "usage: lc [--host H] [--web PORT] [--game PORT] [--cache DIR] COMMAND
  check             play through a series of checks (the world must allow debug commands)
  swarm N [SECS]    run N sessions that wander about, and report what they cost
  shot NAME STEP... log in as NAME and follow steps such as 'tab 3', 'say hi', 'do CHEAT',
                    'close', 'wait TICKS', 'move X Y', 'click X Y', 'menu X Y' (right button),
                    'drag X Y TO_X TO_Y', 'type TEXT' and 'shot FILE.png'";

fn run() -> Result {
    let mut world = World { host: "127.0.0.1".into(), web_port: 18888, game_port: 43694 };
    let mut cache = String::from(".harness/cache");
    let mut words = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match arg.as_str() {
            "--host" => world.host = value()?,
            "--web" => world.web_port = value()?.parse()?,
            "--game" => world.game_port = value()?.parse()?,
            "--cache" => cache = value()?,
            _ => words.push(arg),
        }
    }
    let files = Files::new(cache)?;
    let assets = OnceLock::new();
    let connect = || -> Result<Driver> {
        // One copy of the game files serves every driver in the process.
        let assets = assets.get_or_init(|| lc_net::load_assets(&world, &files).map(Arc::new).map_err(|e| e.to_string())).clone()?;
        Ok(Driver::new(&world, assets, files.clone(), Policy::default())?)
    };
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check"] => check::run(connect),
        ["swarm", n] => swarm::run(connect, n.parse()?, 60),
        ["swarm", n, secs] => swarm::run(connect, n.parse()?, secs.parse()?),
        ["shot", name, ref steps @ ..] => shot::run(&world, &files, connect()?, name, steps),
        _ => Err(USAGE.into()),
    }
}

/// An account of the private world, which creates them on first login.
pub fn account(name: String) -> (Credentials, Options) {
    (Credentials { username: name, password: "harness".into() }, Options::default())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
