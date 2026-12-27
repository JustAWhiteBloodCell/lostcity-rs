//! Many sessions at once: how much does each one cost?

use crate::{Result, account};
use lc_client::Event;
use lc_net::Driver;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    time::{Duration, Instant},
};

/// Resident memory in KiB and CPU time used, of this process.
pub fn usage() -> (i64, Duration) {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = status.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().split(' ').next()?.parse().ok()).unwrap_or(0);
    // The scheduler counts in nanoseconds, per thread.
    let threads = fs::read_dir("/proc/self/task").into_iter().flatten().flatten();
    let ran = threads.filter_map(|t| fs::read_to_string(t.path().join("schedstat")).ok()?.split(' ').next()?.parse::<u64>().ok()).sum();
    (rss, Duration::from_nanos(ran))
}

pub fn run(connect: impl Fn() -> Result<Driver>, count: usize, seconds: u64) -> Result {
    let (bare, _) = usage();
    let mut driver = connect()?;
    let (loaded, _) = usage();
    println!("game files: {} KiB", loaded - bare);

    let started = Instant::now();
    let ids: Vec<_> = (0..count)
        .map(|i| {
            let (credentials, options) = account(format!("swarm{i}"));
            driver.add(credentials, options)
        })
        .collect();
    let mut random = 0x9e37_79b9u32;
    let mut below = |n: i32| {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        (random % n as u32) as i32
    };
    let mut ticks: BTreeMap<_, u32> = BTreeMap::new();
    let mut ready = HashSet::new();
    let mut begin = None;
    let mut walks = 0;
    loop {
        if ready.len() == count && begin.is_none() {
            println!("{count} sessions ready after {:.1} s", started.elapsed().as_secs_f32());
            ticks.clear();
            begin = Some((Instant::now(), usage().1, traffic(&driver)));
        }
        if begin.as_ref().is_some_and(|b| b.0.elapsed().as_secs() >= seconds) {
            break;
        }
        if begin.is_none() && started.elapsed().as_secs() > 30 {
            let stuck = ids.iter().filter(|&&id| driver.session(id).is_none_or(|s| s.game().scene.is_none())).take(3);
            let stuck: Vec<_> = stuck.map(|&id| (driver.session(id).map(|s| s.status().clone()), driver.link(id))).collect();
            return Err(format!("only {} of {count} sessions are ready, for example {stuck:?}", ready.len()).into());
        }
        for id in driver.turn(Duration::from_millis(100))? {
            let Some(s) = driver.session_mut(id) else { continue };
            while let Some(event) = s.next_event() {
                match event {
                    Event::SceneReady if ready.insert(id) => {
                        s.close_modal();
                        // Lumbridge, Varrock, Falador, Draynor: shared scenes, but not only one.
                        let place = ["0,50,50,22,18", "0,50,53,13,32", "0,46,52,21,50", "0,48,50,20,50"][id.0 % 4];
                        s.command(&format!("tele {place}"));
                    }
                    Event::Tick => {
                        *ticks.entry(id).or_default() += 1;
                        if below(8) == 0 {
                            let (x, z) = s.game().me.entity.tile();
                            walks += s.walk_to(x + below(17) - 8, z + below(17) - 8, false) as u32;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let Some((since, cpu_before, before)) = begin else { return Ok(()) };
    let (wall, (rss, cpu), after) = (since.elapsed(), usage(), traffic(&driver));
    let cpu = cpu - cpu_before;
    let alive = ids.iter().filter(|&&id| driver.session(id).is_some_and(|s| s.is_in_game())).count();
    let total: u32 = ticks.values().sum();
    println!("{alive} of {count} still in game, {walks} walks, {} packets, {} bytes, {} unread remainders", after.1 - before.1, after.0 - before.0, after.2);
    println!("memory: {} KiB per session", (rss - loaded) / count.max(1) as i64);
    println!("cpu: {:.2}% of a core, {:.1} us per session and game tick", cpu.as_secs_f64() / wall.as_secs_f64() * 100.0, cpu.as_secs_f64() * 1e6 / total.max(1) as f64);
    println!("game ticks: {:.0} ms apart on average", wall.as_secs_f64() * 1e3 * count as f64 / total.max(1) as f64);

    for &id in &ids {
        if let Some(s) = driver.session_mut(id) {
            s.logout();
        }
    }
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && ids.iter().any(|&id| driver.session(id).is_some_and(|s| s.is_in_game())) {
        driver.turn(Duration::from_millis(100))?;
    }
    if alive == count && after.2 == 0 { Ok(()) } else { Err("some sessions did not make it, or packets were misread".into()) }
}

fn traffic(driver: &Driver) -> (u64, u64, u64) {
    driver.ids().filter_map(|id| driver.session(id)).map(|s| s.traffic()).fold((0, 0, 0), |a, t| (a.0 + t.bytes_in, a.1 + t.packets_in, a.2 + t.leftovers))
}
