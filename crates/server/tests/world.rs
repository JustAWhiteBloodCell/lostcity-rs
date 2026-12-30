//! Lets the whole world run without a network.

use lc_io::Isaac;
use lc_server::{config::Config, home::Home, orders::Order, player::Player, save::Character, socket::{Line, Socket}, world::World};
use std::{path::Path, sync::Arc, time::Duration};

const NO_TIMEOUT: u8 = 181;

fn world() -> Option<World> {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.harness/engine");
    if !engine.join("data/pack/server/script.dat").exists() {
        eprintln!("skipped: there is no built content in .harness");
        return None;
    }
    let config = Arc::new(Config::default());
    let home = Home::new(&engine, &config.content);
    let content = home.content(&config).unwrap();
    Some(home.world(config, &content).unwrap())
}

#[test]
fn runs() {
    let Some(mut world) = world() else { return };
    let mut character = Character::new(&world.types);
    (character.x, character.z) = (3222, 3218);
    let seed = [1, 2, 3, 4];
    let mut keys = Isaac::new(&seed);
    let line = Line::new(|| {});
    let socket = Socket::new("session".into(), "127.0.0.1".into(), line.clone(), seed);
    world.join(Player::new("tester", character, Some(socket), true, 0));
    assert!(world.npc_count > 5000);
    let (mut longest, mut total, mut sent) = (Duration::ZERO, Duration::ZERO, 0);
    for _ in 0..500 {
        // The client has nothing to say but that it is still there.
        line.receive(&[NO_TIMEOUT.wrapping_add(keys.next_u32() as u8)]);
        world.cycle();
        longest = longest.max(world.stats.total);
        total += world.stats.total;
        sent += line.outgoing().len();
    }
    println!("ticks took {:?} on average and {longest:?} at most", total / 500);
    assert!(sent > 1000);
    let id = world.player_named("tester").expect("still here");
    assert!(world.players[id].tabs.iter().any(|&t| t != -1), "the login script opens the tabs");
    assert!(world.orders.iter().any(|o| matches!(o, Order::Session { .. })));

    // Silence means the connection is lost, and that the character has to be saved.
    (0..110).for_each(|_| world.cycle());
    assert!(world.player_named("tester").is_none());
    assert!(world.is_leaving("tester"));
    assert!(world.orders.iter().any(|o| matches!(o, Order::Logout { name, .. } if name == "tester")));
    world.left("tester", true);
    assert!(!world.is_leaving("tester"));
}
