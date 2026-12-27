use lc_client::{Credentials, Event, Options};
use lc_net::{Driver, Files, Policy, World};
use std::{error::Error, sync::Arc, time::{Duration, Instant}};

fn main() -> Result<(), Box<dyn Error>> {
    let world = World { host: "127.0.0.1".into(), web_port: 18888, game_port: 43694 };
    let files = Files::new(".harness/cache")?;
    let start = Instant::now();
    let assets = Arc::new(lc_net::load_assets(&world, &files)?);
    println!("assets in {:?}: {} locs {} npcs {} objs {} seqs", start.elapsed(), assets.config.locs.len(), assets.config.npcs.len(), assets.config.objs.len(), assets.config.seqs.len());
    let mut driver = Driver::new(&world, assets, files, Policy::default())?;
    let name = std::env::args().nth(1).unwrap_or("rustone".into());
    let id = driver.add(Credentials { username: name, password: "test".into() }, Options::default());
    let end = Instant::now() + Duration::from_secs(8);
    let mut ticks = 0;
    while Instant::now() < end {
        for id in driver.turn(Duration::from_millis(500))? {
            let s = driver.session_mut(id).unwrap();
            while let Some(e) = s.next_event() {
                match e {
                    Event::Tick => ticks += 1,
                    Event::Varp(_) | Event::Inventory(_) | Event::Stat(_) => {}
                    e => println!("{:?} {e:?}", start.elapsed()),
                }
            }
        }
    }
    let s = driver.session(id).unwrap();
    let g = s.game();
    println!("{:?} {:?} {:?} ticks {ticks}", s.status(), driver.link(id), s.traffic());
    println!("me {:?} level {} at {:?} base {:?} pid {}", g.me.appearance, g.level, g.me.entity.tile(), g.base, g.pid);
    println!("ui {:?} {:?} {:?} tabs {:?}", g.ui.main, g.ui.side, g.ui.chat, g.ui.tabs);
    println!("stats {:?}", &g.stats[..4]);
    for n in &g.npcs { println!("npc {} {:?} {:?}", n.index, s.assets().config.npcs[n.kind as usize].name, n.entity.tile()); }
    println!("players {} locs {} items {:?}", g.players.len(), g.locs().count(), g.ground_items);
    Ok(())
}
