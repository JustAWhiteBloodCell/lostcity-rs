//! `lc`: plays the game in a window, or drives sessions without one to check and measure the client.

mod art;
mod check;
mod fleet;
mod mcp;
#[cfg(feature = "window")]
mod play;
mod shot;
#[cfg(feature = "sound")]
mod sound;
mod swarm;

use lc_client::{Credentials, Options};
use lc_net::{Driver, Files, Policy, World};
use std::{error::Error, process::ExitCode, sync::{Arc, OnceLock}};

pub type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "usage: lc [--host H] [--web PORT] [--game PORT] [--cache DIR] [--mute] COMMAND
  check             play through a series of checks (the world must allow debug commands)
  swarm N [SECS]    run N sessions that wander about, and report what they cost
  play [NAME...]    open a window to play in. Characters that are named log in by themselves, with
                    LC_PASSWORD as their password. F1 to F12 choose which one to see and play,
                    and the first key that is free gives another title screen to log in with.
                    --mute leaves out the sound
  run SCRIPT NAME...
                    play characters by a Lua script, without drawing anything
  mcp               let an agent start bots, run Lua in them and look at the game, by the Model
                    Context Protocol on standard input and output
  shot NAME STEP... log in as NAME and follow steps such as 'tab 3', 'say hi', 'do CHEAT',
                    'close', 'wait TICKS', 'move X Y', 'click X Y', 'menu X Y' (right button),
                    'drag X Y TO_X TO_Y', 'type TEXT' and 'shot FILE.png'; the name '-'
                    stays on the title screen";

fn run() -> Result {
    let mut world = World { host: "127.0.0.1".into(), web_port: 18888, game_port: 43694 };
    let mut cache = String::from(".harness/cache");
    let (mut words, mut mute) = (Vec::new(), false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match arg.as_str() {
            "--host" => world.host = value()?,
            "--web" => world.web_port = value()?.parse()?,
            "--game" => world.game_port = value()?.parse()?,
            "--cache" => cache = value()?,
            "--mute" => mute = true,
            _ => words.push(arg),
        }
    }
    let files = Files::new(cache)?;
    let assets = OnceLock::new();
    let connect = || -> Result<Driver> {
        // One copy of the game files serves every driver in the process.
        let assets = assets.get_or_init(|| lc_net::load_checksums(&world).and_then(|sums| lc_net::load_assets(&world, &files, sums)).map(Arc::new).map_err(|e| e.to_string())).clone()?;
        Ok(Driver::new(&world, assets, files.clone(), Policy::default())?)
    };
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check"] => check::run(connect),
        ["swarm", n] => swarm::run(connect, n.parse()?, 60),
        ["swarm", n, secs] => swarm::run(connect, n.parse()?, secs.parse()?),
        #[cfg(feature = "window")]
        ["play", ref names @ ..] => play::run(&world, &files, names, mute),
        ["run", script, ref names @ ..] if !names.is_empty() => fleet::run(&world, &files, connect()?, script, names),
        ["mcp"] => mcp::run(&world, &files, connect()?),
        ["shot", name, ref steps @ ..] => shot::run(&world, &files, connect, name, steps),
        _ => {
            // Without a window there is nothing to mute.
            let _ = mute;
            Err(USAGE.into())
        }
    }
}

/// An account to log in with. The private world creates them on first login, with any password.
pub fn account(name: String) -> (Credentials, Options) {
    let password = std::env::var("LC_PASSWORD").unwrap_or_else(|_| "harness".into());
    (Credentials { username: name, password }, Options::default())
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
