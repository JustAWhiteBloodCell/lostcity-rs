//! `lc`: plays the game in a window, or drives sessions without one to check and measure the client.

mod art;
mod check;
mod fleet;
mod host;
mod mcp;
#[cfg(feature = "window")]
mod play;
mod shot;
#[cfg(feature = "sound")]
mod sound;
mod swarm;

use lc_client::{Credentials, Options};
use lc_net::{Driver, Files, Policy, World};
use lc_script::Rules;
use std::{error::Error, process::ExitCode, sync::{Arc, OnceLock}, time::Duration};

pub type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "usage: lc [--host H] [--web PORT] [--game PORT] [--cache DIR] [--mute] [--rs-sdk] [--tick MS] COMMAND
  check [PART]      play through a series of checks, or those with PART in their name (the world must allow
                    debug commands)
  swarm N [SECS]    run N sessions that wander about, and report what they cost
  play [NAME...]    open a window to play in. Characters that are named log in by themselves, with
                    LC_PASSWORD as their password. F1 to F12 choose which one to see and play,
                    and the first key that is free gives another title screen to log in with.
                    --mute leaves out the sound
  run SCRIPT NAME...
                    play characters by a Lua script, without drawing anything
  mcp               let an agent start bots, run Lua in them and look at the game, by the Model
                    Context Protocol on standard input and output
  host DIR GUIDE    play the characters of many users, as told over sockets in a folder. GUIDE is the
                    text about scripts for their agents
  serve DIR [PART]  run a world. DIR is the folder of the original server, with the content that it built, its
                    settings, saves and database. PART is one of
                      world    the world, which is what runs if no part is named
                      setup    a page to change the settings on, and then the world
                      login, friend, logger
                               one of the servers that worlds share
                      migrate  only bring the tables of the database up to date
                    --web and --game replace the ports of the settings, and 0 finds free ones. With
                    --ephemeral, accounts, saves and logs are only in memory: the world starts without
                    any and forgets them when it ends, for tests
  lint FILE...      tell whether files can be read as Lua, without running them
  relay SOCKET      connect standard input and output to one of these sockets
  shot NAME STEP... log in as NAME and follow steps such as 'tab 3', 'say hi', 'do CHEAT',
                    'close', 'wait TICKS', 'move X Y', 'click X Y', 'menu X Y' (right button),
                    'drag X Y TO_X TO_Y', 'type TEXT' and 'shot FILE.png'; the name '-'
                    stays on the title screen
--rs-sdk is for worlds of rs-sdk, which have other levels and longer chat. --tick is how long a game tick
takes there, 600 if not told. --dealer names the one character to trade with where trades are gifts";

/// What is special about the world, for scripts and for sessions.
static WORLD: OnceLock<(Rules, bool)> = OnceLock::new();

pub fn rules() -> &'static Rules {
    &WORLD.get_or_init(Default::default).0
}

fn run() -> Result {
    let mut world = World { host: "127.0.0.1".into(), web_port: 18888, game_port: 43694 };
    let mut cache = String::from(".harness/cache");
    let mut ports = (None, None);
    let mut ephemeral = false;
    let (mut words, mut mute, mut rs_sdk, mut rules) = (Vec::new(), false, false, Rules::default());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match arg.as_str() {
            "--host" => world.host = value()?,
            "--web" => ports.0 = Some(value()?.parse()?),
            "--game" => ports.1 = Some(value()?.parse()?),
            "--ephemeral" => ephemeral = true,
            "--cache" => cache = value()?,
            "--mute" => mute = true,
            "--rs-sdk" => rs_sdk = true,
            "--tick" => rules.tick = value()?.parse::<u32>()?.max(1),
            "--dealer" => rules.dealer = Some(value()?.to_lowercase()),
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            flag if flag.starts_with("--") => return Err(format!("there is no option {flag}\n{USAGE}").into()),
            _ => words.push(arg),
        }
    }
    if ephemeral && !matches!(words.iter().map(String::as_str).collect::<Vec<_>>()[..], ["serve", _] | ["serve", _, "world"]) {
        return Err("--ephemeral is for serving a world".into());
    }
    (world.web_port, world.game_port) = (ports.0.unwrap_or(world.web_port), ports.1.unwrap_or(world.game_port));
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["relay", socket] => return host::relay(socket),
        #[cfg(feature = "server")]
        ["serve", dir, ref part @ ..] => {
            use lc_serve::Role::*;
            let role = match part {
                [] | ["world"] => World,
                ["setup"] => Setup,
                ["login"] => Login,
                ["friend"] => Friend,
                ["logger"] => Logger,
                ["migrate"] => Migrate,
                _ => return Err(USAGE.into()),
            };
            return lc_serve::serve(dir.as_ref(), role, lc_serve::Options { ephemeral, web_port: ports.0, port: ports.1 }).map_err(|e| e as Box<dyn Error>);
        }
        ["lint", ref files @ ..] if !files.is_empty() => {
            let mut bad = 0;
            for file in files {
                if let Err(why) = lc_script::check(file, &std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?) {
                    eprintln!("{why}");
                    bad += 1;
                }
            }
            return if bad == 0 { Ok(()) } else { Err(format!("{bad} of {} files cannot be read", files.len()).into()) };
        }
        _ => {}
    }
    // Hundreds of characters share one process there, so none may take much of it. It also outlives the
    // world, which may be away for a while.
    let hosts = words.first().is_some_and(|w| w == "host");
    if hosts {
        (rules.patience, rules.memory) = (Duration::from_millis(300), 32 << 20);
    }
    let policy = if hosts { Policy { retries: u32::MAX, ..Policy::default() } } else { Policy::default() };
    let _ = WORLD.set((rules, rs_sdk));
    let files = Files::new(cache)?;
    let assets = OnceLock::new();
    let connect = || -> Result<Driver> {
        // One copy of the game files serves every driver in the process.
        let assets = assets.get_or_init(|| lc_net::load_checksums(&world).and_then(|sums| lc_net::load_assets(&world, &files, sums)).map(Arc::new).map_err(|e| e.to_string())).clone()?;
        Ok(Driver::new(&world, assets, files.clone(), policy)?)
    };
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check"] => check::run(connect, ""),
        ["check", part] => check::run(connect, part),
        ["swarm", n] => swarm::run(connect, n.parse()?, 60),
        ["swarm", n, secs] => swarm::run(connect, n.parse()?, secs.parse()?),
        #[cfg(feature = "window")]
        ["play", ref names @ ..] => play::run(&world, &files, names, mute),
        ["run", script, ref names @ ..] if !names.is_empty() => fleet::run(&world, &files, connect()?, script, names),
        ["host", dir, guide] => host::run(&world, &files, connect()?, dir, guide),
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
    credentials(name, password)
}

/// The same for an account with a password of its own.
pub fn credentials(username: String, password: String) -> (Credentials, Options) {
    let rs_sdk = WORLD.get_or_init(Default::default).1;
    (Credentials { username, password }, Options { rs_sdk, ..Options::default() })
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
