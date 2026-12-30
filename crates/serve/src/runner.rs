//! The thread that the world lives on. Others talk to it with messages, which it takes in between ticks.

use crate::metrics::Metrics;
use lc_io::text;
use lc_server::{
    coord::Coord,
    home::Content,
    orders::{Order, Relay},
    player::Player,
    save::Character,
    socket::{Line, Socket},
    world::World,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// Answers to clients who want to log in.
pub mod answer {
    pub const WRONG_PASSWORD: u8 = 3;
    pub const BANNED: u8 = 4;
    pub const ALREADY_IN: u8 = 5;
    pub const UPDATED: u8 = 6;
    pub const FULL: u8 = 7;
    pub const OFFLINE: u8 = 8;
    pub const BAD_SESSION: u8 = 10;
    pub const REJECTED: u8 = 11;
    pub const MEMBERS_WORLD: u8 = 12;
    pub const TRY_AGAIN: u8 = 13;
    pub const TOO_MANY: u8 = 16;
    pub const MEMBERS_AREA: u8 = 17;
    pub const JUST_LEFT: u8 = 21;
}

/// How long ticks can be late before they are not made up for.
const LATE: Duration = Duration::from_secs(10);
/// How long to wait for saves after the world broke.
const LAST_SAVES: Duration = Duration::from_secs(60);

/// Somebody whom the login server let in.
pub struct Newcomer {
    pub name: String,
    pub save: Vec<u8>,
    pub session: String,
    pub address: String,
    pub line: Arc<Line>,
    pub seed: [u32; 4],
    pub reconnecting: bool,
    pub low_memory: bool,
    pub staff: i32,
    pub members: bool,
    pub messages: i32,
    pub muted_until: Option<i64>,
}

/// How things are for somebody who wants to log in.
pub struct Status {
    pub players: usize,
    pub is_leaving: bool,
    pub is_here: bool,
}

pub enum ToWorld {
    Ask { name: String, answer: oneshot::Sender<Status> },
    Join(Box<Newcomer>),
    /// The save of somebody who left was kept, or not.
    Left { name: String, saved: bool },
    Relay(Relay),
    Friends { of: i64, friends: Vec<(i32, i64)> },
    Ignores { of: i64, ignored: Vec<i64> },
    Whisper { from: i64, staff: i32, id: i32, to: i64, text: String },
    /// The friend server was away, and does not know who is here.
    MeetFriends,
    Loaded { content: Box<Content>, clear_shops: bool },
}

fn turn_away(line: &Line, answer: u8) {
    line.send(&[answer]);
    line.close();
}

fn join(world: &mut World, new: Newcomer) {
    let forget = |world: &mut World| world.orders.push(Order::ForceLogout { name: new.name.clone() });
    let character = match Character::load(&world.types, &new.save) {
        Ok(character) => character,
        Err(e) => {
            eprintln!("Could not load the save of {}: {e}", new.name);
            turn_away(&new.line, answer::TRY_AGAIN);
            return forget(world);
        }
    };
    if world.is_leaving(&new.name) {
        return turn_away(&new.line, answer::ALREADY_IN);
    }
    let socket = Socket::new(new.session.clone(), new.address, new.line.clone(), new.seed);
    let mut player = Player::new(&new.name, character, Some(socket), world.config.client_routes, world.tick);
    if !world.config.members && !world.is_free(player.at.x, player.at.z) {
        if new.members {
            turn_away(&new.line, answer::MEMBERS_AREA);
            return forget(world);
        }
        player.at = Coord { x: 3221, z: 3219, level: 0 };
    }
    player.session = new.session;
    player.reconnecting = new.reconnecting;
    player.low_memory = new.low_memory;
    player.staff = new.staff;
    player.members = new.members;
    player.messages = new.messages;
    player.muted_until = new.muted_until;
    world.join(player);
}

fn handle(world: &mut World, message: ToWorld) {
    match message {
        ToWorld::Ask { name, answer } => {
            let _ = answer.send(Status { players: world.player_count(), is_leaving: world.is_leaving(&name), is_here: world.player_named(&name).is_some() });
        }
        ToWorld::Join(new) => join(world, *new),
        ToWorld::Left { name, saved } => world.left(&name, saved),
        ToWorld::Relay(relay) => world.relayed(relay),
        ToWorld::Friends { of, friends } => world.friends_are(of, &friends),
        ToWorld::Ignores { of, ignored } => world.ignores_are(of, &ignored),
        ToWorld::Whisper { from, staff, id, to, text } => world.whispered(from, staff, id, to, &text),
        ToWorld::MeetFriends => world.everybody().into_iter().for_each(|id| world.tell_friends(id)),
        ToWorld::Loaded { content, clear_shops } => {
            world.reload(content.types, content.scripts, clear_shops);
            println!("Loaded the content again");
        }
    }
}

/// Runs the world until it is shut down. True if that is what happened, and not an accident.
pub fn run(mut world: World, messages: &Receiver<ToWorld>, orders: &UnboundedSender<Vec<Order>>, metrics: &Metrics) -> bool {
    let mut next = Instant::now() + world.pace;
    // Since when only saves are waited for.
    let mut ending = None;
    let pass_on = |world: &mut World| {
        if !world.orders.is_empty() {
            let _ = orders.send(std::mem::take(&mut world.orders));
        }
    };
    loop {
        match messages.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(message) => {
                if catch_unwind(AssertUnwindSafe(|| handle(&mut world, message))).is_err() {
                    eprintln!("Could not handle a message to the world");
                }
                pass_on(&mut world);
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(next.saturating_duration_since(Instant::now())),
        }
        if catch_unwind(AssertUnwindSafe(|| world.cycle())).is_err() {
            eprintln!("The world broke at tick {}. Everybody is saved, and it ends.", world.tick);
            break;
        }
        pass_on(&mut world);
        metrics.tick(&world);
        if world.config.debug_profile {
            profile(&world);
        }
        if world.finished {
            println!("The server is down");
            return true;
        }
        let mut pace = world.pace;
        if world.is_shutdown() {
            if world.player_count() > 0 {
                // Once everybody was told, there is nothing left to be on time for.
                pace = pace.min(Duration::from_millis(10));
            } else if ending.get_or_insert_with(Instant::now).elapsed() > LAST_SAVES {
                world.rescue_saves();
                pass_on(&mut world);
                println!("The server is down");
                return true;
            }
        }
        next += pace;
        let now = Instant::now();
        if now.saturating_duration_since(next) > LATE {
            next = now;
        }
    }
    world.save_everybody();
    pass_on(&mut world);
    let end = Instant::now() + LAST_SAVES;
    while world.saves_left() > 0
        && let Ok(message) = messages.recv_timeout(end.saturating_duration_since(Instant::now()))
    {
        if let ToWorld::Left { name, saved: true } = message {
            world.left(&name, true);
        }
    }
    world.rescue_saves();
    pass_on(&mut world);
    false
}

/// Says how long ticks take: those that take too long, and now and then one.
fn profile(world: &World) {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let stats = &world.stats;
    if stats.total > world.pace {
        let parts: Vec<_> = stats.parts.iter().map(|(name, took)| format!("{name} {:.1}", ms(*took))).collect();
        eprintln!("Tick {} was slow: {:.1} ms ({})", world.tick, ms(stats.total), parts.join(", "));
    } else if world.tick % 100 == 0 {
        println!("Tick {}: {:.1} ms, {} players, {} npcs", world.tick, ms(stats.total), world.player_count(), world.npc_count);
    }
}

/// What a name becomes in accounts. Nothing if none of it is left.
pub fn safe_name(name: &str) -> Option<String> {
    let hash = text::to_userhash(name);
    (hash != 0).then(|| text::from_userhash(hash))
}
