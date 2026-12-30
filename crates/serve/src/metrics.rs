//! Numbers about the world for Prometheus, under the names that the original gives them.

use lc_server::world::World;
use std::{fmt::Write, sync::{Mutex, PoisonError}, time::Duration};

const CYCLE: &[f64] = &[10., 20., 30., 50., 80., 100., 150., 200., 250., 300., 400., 450., 550., 600., 800., 1000.];
const CLIENTS: &[f64] = &[10., 30., 50., 100., 200., 300., 400.];
const PART: &[f64] = &[10., 20., 30., 40., 50., 100.];
const LOGINS: &[f64] = &[10., 30., 50., 100.];
const ATTEMPT: &[f64] = &[100., 250., 500., 1000., 2500., 5000.];

/// Phases of a tick, and how the original counts them.
const PARTS: [(&str, &str, &str, &[f64]); 8] = [
    ("world", "lostcity_cycle_world_ms", "World (not overall) processing duration in milliseconds.", PART),
    ("client in", "lostcity_cycle_client_in_ms", "Client In processing duration in milliseconds.", CLIENTS),
    ("client out", "lostcity_cycle_client_out_ms", "Client Out processing duration in milliseconds.", CLIENTS),
    ("npcs", "lostcity_cycle_npc_ms", "NPC processing duration in milliseconds.", PART),
    ("players", "lostcity_cycle_player_ms", "Player processing duration in milliseconds.", PART),
    ("zones", "lostcity_cycle_zone_ms", "Zone processing duration in milliseconds.", PART),
    ("logins", "lostcity_cycle_login_ms", "Login processing duration in milliseconds.", LOGINS),
    ("logouts", "lostcity_cycle_logout_ms", "Logout processing duration in milliseconds.", LOGINS),
];

struct Histogram {
    name: &'static str,
    help: &'static str,
    limits: &'static [f64],
    counts: Vec<u64>,
    sum: f64,
    count: u64,
}

impl Histogram {
    fn new(name: &'static str, help: &'static str, limits: &'static [f64]) -> Self {
        Histogram { name, help, limits, counts: vec![0; limits.len()], sum: 0.0, count: 0 }
    }
    fn observe(&mut self, took: Duration) {
        let ms = took.as_secs_f64() * 1000.0;
        self.limits.iter().zip(&mut self.counts).filter(|(limit, _)| ms <= **limit).for_each(|(_, count)| *count += 1);
        self.sum += ms;
        self.count += 1;
    }
    fn write(&self, out: &mut String, node: i32) {
        let Histogram { name, help, sum, count, .. } = self;
        let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} histogram");
        for (limit, count) in self.limits.iter().zip(&self.counts) {
            let _ = writeln!(out, "{name}_bucket{{le=\"{limit}\",nodeId=\"{node}\"}} {count}");
        }
        let _ = writeln!(out, "{name}_bucket{{le=\"+Inf\",nodeId=\"{node}\"}} {count}\n{name}_sum{{nodeId=\"{node}\"}} {sum}\n{name}_count{{nodeId=\"{node}\"}} {count}\n");
    }
}

struct All {
    players: usize,
    npcs: usize,
    cycle: Histogram,
    parts: Vec<Histogram>,
    bytes: [usize; 2],
    events: usize,
    attempts: usize,
    login: Histogram,
}

pub struct Metrics {
    node: i32,
    all: Mutex<All>,
}

impl Metrics {
    pub fn new(node: i32) -> Self {
        let all = All {
            players: 0,
            npcs: 0,
            cycle: Histogram::new("lostcity_cycle_ms", "Overall processing duration in milliseconds.", CYCLE),
            parts: PARTS.iter().map(|p| Histogram::new(p.1, p.2, p.3)).collect(),
            bytes: [0; 2],
            events: 0,
            attempts: 0,
            login: Histogram::new("lostcity_login_time_ms", "Login processing duration in milliseconds.", ATTEMPT),
        };
        Metrics { node, all: Mutex::new(all) }
    }
    fn with<T>(&self, act: impl FnOnce(&mut All) -> T) -> T {
        act(&mut self.all.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn tick(&self, world: &World) {
        self.with(|all| {
            (all.players, all.npcs) = (world.player_count(), world.npc_count);
            all.cycle.observe(world.stats.total);
            for (part, histogram) in PARTS.iter().zip(&mut all.parts) {
                if let Some((_, took)) = world.stats.parts.iter().find(|p| p.0 == part.0) {
                    histogram.observe(*took);
                }
            }
            all.bytes[0] += world.stats.bytes_in;
            all.bytes[1] += world.stats.bytes_out;
        });
    }
    pub fn events(&self, count: usize) {
        self.with(|all| all.events += count);
    }
    pub fn attempt(&self) {
        self.with(|all| all.attempts += 1);
    }
    pub fn login(&self, took: Duration) {
        self.with(|all| all.login.observe(took));
    }

    pub fn text(&self) -> String {
        let node = self.node;
        self.with(|all| {
            let mut out = String::new();
            for (name, kind, help, value) in [
                ("lostcity_active_players", "gauge", "Active player count.", all.players),
                ("lostcity_active_npcs", "gauge", "Active NPC count.", all.npcs),
                ("lostcity_cycle_bandwidth_in_bytes", "counter", "Total incoming bandwidth in bytes.", all.bytes[0]),
                ("lostcity_cycle_bandwidth_out_bytes", "counter", "Total outgoing bandwidth in bytes.", all.bytes[1]),
                ("lostcity_session_events_published", "counter", "Total number of session events published.", all.events),
                ("lostcity_login_attempts", "counter", "Total login attempts.", all.attempts),
            ] {
                let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} {kind}\n{name}{{nodeId=\"{node}\"}} {value}\n");
            }
            [&all.cycle, &all.login].into_iter().chain(&all.parts).for_each(|h| h.write(&mut out, node));
            out
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        let metrics = Metrics::new(10);
        metrics.login(Duration::from_millis(200));
        metrics.login(Duration::from_secs(9));
        let text = metrics.text();
        for line in ["login_time_ms_bucket{le=\"100\",nodeId=\"10\"} 0", "login_time_ms_bucket{le=\"250\",nodeId=\"10\"} 1", "login_time_ms_sum{nodeId=\"10\"} 9200", "login_time_ms_count{nodeId=\"10\"} 2"] {
            assert!(text.contains(line), "{line} is missing in {text}");
        }
    }
}
