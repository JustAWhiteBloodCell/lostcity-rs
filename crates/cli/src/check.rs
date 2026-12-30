//! Plays the game with a couple of sessions, comparing the client's idea of the world with the server's.

use crate::{Result, account};
use lc_client::{Event, Game, Message, MessageKind, Session, Status, Verb};
use lc_net::{Driver, SessionId};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const INVENTORY: u16 = 3214;
const TICK: Duration = Duration::from_millis(600);

pub struct Player {
    pub driver: Driver,
    pub messages: HashMap<SessionId, Vec<Message>>,
}

impl Player {
    /// Runs until a condition holds, and fails after a number of game ticks.
    pub fn until(&mut self, what: &str, id: SessionId, ticks: u32, mut done: impl FnMut(&Session, &[Message]) -> bool) -> Result {
        let end = Instant::now() + TICK * ticks;
        loop {
            let messages = self.messages.entry(id).or_default();
            let session = self.driver.session(id).ok_or("no session")?;
            if done(session, messages) {
                return Ok(());
            }
            if let Status::Failed(e) = session.status() {
                return Err(format!("{what}: {e}").into());
            }
            if Instant::now() > end {
                return Err(format!("{what}: did not happen. Position {:?}, last messages {:?}", session.game().me.entity.tile(), messages.iter().rev().take(3).collect::<Vec<_>>()).into());
            }
            for id in self.driver.turn(Duration::from_millis(50))? {
                let Some(s) = self.driver.session_mut(id) else { continue };
                while let Some(event) = s.next_event() {
                    if let Event::Message(m) = event {
                        self.messages.entry(id).or_default().push(m);
                    }
                }
            }
        }
    }

    fn login(&mut self, name: &str) -> Result<SessionId> {
        self.login_with(name, false)
    }

    pub fn login_with(&mut self, name: &str, animate: bool) -> Result<SessionId> {
        let (credentials, mut options) = account(name.to_owned());
        options.animate = animate;
        let id = self.driver.add(credentials, options);
        self.until("login", id, 20, |s, _| s.is_in_game() && s.game().scene.is_some() && s.game().me.appearance.is_some())?;
        Ok(id)
    }

    /// Takes a new character through the design screen and past the tutorial, as a person would.
    pub fn start(&mut self, id: SessionId) -> Result {
        let design = self.driver.session(id).ok_or("no session")?.default_design(true);
        self.act(id, |s| s.save_design(&lc_client::Design { colours: [3, 2, 1, 4, 5], ..design }))?;
        self.until("new looks", id, 5, |s, _| s.game().me.appearance.as_ref().is_some_and(|a| a.gender == 1 && a.colours == [3, 2, 1, 4, 5]))?;
        self.act(id, Session::close_modal)?;
        self.talk_to(id, "RuneScape Guide")?;
        self.act(id, Session::resume_chat)?;
        self.until("offer to skip the tutorial", id, 8, |s, _| s.game().ui.chat.is_some() && !s.game().ui.resumed)?;
        if !self.act(id, |s| s.choose("Yes please."))? {
            return Err(format!("cannot skip the tutorial, the dialogue says {:?}", self.driver.session(id).map(Session::dialogue)).into());
        }
        self.until("arriving in Lumbridge", id, 10, |s, _| s.game().scene.is_some() && s.game().me.entity.tile() == (3222, 3222))
    }

    fn talk_to(&mut self, id: SessionId, name: &str) -> Result {
        let find = |s: &Session| s.game().npcs.iter().find(|n| s.assets().config.npcs[n.kind as usize].name.as_deref() == Some(name)).map(|n| n.index);
        self.until(name, id, 60, |s, _| find(s).is_some())?;
        let npc = self.driver.session(id).and_then(find).ok_or("gone")?;
        // Somebody who walks around a corner at that moment cannot be reached, so it takes another click.
        for _ in 0..5 {
            self.act(id, |s| s.use_npc(npc, Verb::Op(1)))?;
            let mut lost = false;
            self.until("dialogue", id, 80, |s, m| {
                lost = m.iter().any(|m| m.text == "I can't reach that!");
                lost || s.game().ui.chat.is_some()
            })?;
            if !lost {
                return Ok(());
            }
        }
        Err(format!("{name} is never reached").into())
    }

    pub fn act<T>(&mut self, id: SessionId, action: impl FnOnce(&mut Session) -> T) -> Result<T> {
        self.messages.entry(id).or_default().clear();
        Ok(action(self.driver.session_mut(id).ok_or("no session")?))
    }

    fn game(&self, id: SessionId) -> Result<&Game> {
        Ok(self.driver.session(id).ok_or("no session")?.game())
    }

    /// Asks the server where a session is, and compares. The last step may still be on its way, so this can take more than one try.
    fn same_place(&mut self, id: SessionId) -> Result {
        self.compare_places(id).or_else(|_| self.compare_places(id))
    }
    fn compare_places(&mut self, id: SessionId) -> Result {
        self.act(id, |s| s.command("getcoord"))?;
        let mut answer = None;
        self.until("asking for coordinates", id, 8, |_, m| {
            answer = m.iter().find_map(|m| {
                let n: Vec<i32> = m.text.split(',').map(|n| n.trim().parse()).collect::<std::result::Result<_, _>>().ok()?;
                <[i32; 5]>::try_from(n).ok()
            });
            answer.is_some()
        })?;
        let [level, mx, mz, lx, lz] = answer.ok_or("no answer")?;
        let game = self.game(id)?;
        let (ours, theirs) = ((game.level as i32, game.me.entity.tile()), (level, (mx * 64 + lx, mz * 64 + lz)));
        if ours == theirs { Ok(()) } else { Err(format!("we think {ours:?}, the server {theirs:?}").into()) }
    }

    /// Teleports to a world tile.
    fn go(&mut self, id: SessionId, level: i32, x: i32, z: i32) -> Result {
        self.act(id, |s| {
            s.close_modal();
            s.command(&format!("tele {level},{},{},{},{}", x >> 6, z >> 6, x & 63, z & 63));
        })?;
        self.until("teleport", id, 15, |s, _| s.game().me.entity.tile() == (x, z) && s.game().level as i32 == level && s.game().scene.is_some())
    }

    fn walk(&mut self, id: SessionId, x: i32, z: i32) -> Result<bool> {
        if !self.act(id, |s| s.walk_to(x, z, true))? {
            return Ok(false);
        }
        let near = |a: (i32, i32)| (a.0 - x).abs() <= 1 && (a.1 - z).abs() <= 1;
        self.until(&format!("walk to {x}, {z}"), id, 60, |s, _| near(s.game().me.entity.tile()))?;
        Ok(true)
    }
}

fn count(game: &Game, id: u16) -> i32 {
    game.ui.inventory(INVENTORY).iter().flatten().filter(|i| i.id == id).map(|i| i.count).sum()
}

fn slot(game: &Game, id: u16) -> Option<u16> {
    game.ui.inventory(INVENTORY).iter().position(|i| i.is_some_and(|i| i.id == id)).map(|i| i as u16)
}

const COINS: u16 = 995;
const BREAD: u16 = 2309;

type Scenario = (&'static str, fn(&mut Player, SessionId, &str) -> Result);

const SCENARIOS: [Scenario; 6] = [
    ("meet another player, walk and chat", meet),
    ("receive, move, drop, pick up and eat items", items),
    ("open a door and walk through it", door),
    ("talk to an NPC", talk),
    ("resume after losing the connection", reconnect),
    ("walk far, across build areas", travel),
];

/// Runs every scenario at the same time, each with its own new character.
/// Plays all scenarios at once, or only those that have `part` in their name.
pub fn run(connect: impl Fn() -> Result<Driver> + Sync, part: &str) -> Result {
    // Fresh names, so that earlier runs leave nothing behind.
    let run = std::process::id() % 100_000;
    let failed = std::thread::scope(|scope| {
        let all = SCENARIOS.iter().enumerate().filter(|(_, s)| s.0.contains(part)).map(|(i, &(what, play))| {
            let connect = &connect;
            scope.spawn(move || {
                let start = Instant::now();
                // Errors are turned into text here, since they cannot all cross threads.
                match scenario(connect, play, &format!("{}{run}", (b'a' + i as u8) as char)) {
                    Ok(packets) => {
                        println!("ok      {what} ({:.1} s, {packets} packets)", start.elapsed().as_secs_f32());
                        false
                    }
                    Err(e) => {
                        println!("FAILED  {what}: {e}");
                        true
                    }
                }
            })
        });
        let all: Vec<_> = all.collect();
        // Somebody whose thread panicked has failed, too.
        all.into_iter().filter_map(|t| t.join().unwrap_or(true).then_some(())).count() > 0
    });
    if failed { Err("some checks failed".into()) } else { Ok(()) }
}

fn scenario(connect: &impl Fn() -> Result<Driver>, play: fn(&mut Player, SessionId, &str) -> Result, name: &str) -> Result<u64> {
    let mut p = Player { driver: connect()?, messages: HashMap::new() };
    let id = p.login(name)?;
    p.start(id)?;
    play(&mut p, id, name)?;
    let mut packets = 0;
    for id in p.driver.ids().collect::<Vec<_>>() {
        p.act(id, Session::logout)?;
        p.until("logout", id, 25, |s, _| *s.status() == Status::LoggedOut)?;
        let t = p.driver.session(id).ok_or("no session")?.traffic();
        if t.leftovers != 0 {
            return Err(format!("{} of {} packets were not read to the end", t.leftovers, t.packets_in).into());
        }
        packets += t.packets_in;
    }
    Ok(packets)
}

fn meet(p: &mut Player, ann: SessionId, name: &str) -> Result {
    let bob = p.login(&format!("{name}b"))?;
    p.go(ann, 0, 3222, 3218)?;
    p.go(bob, 0, 3221, 3219)?;
    let find = |s: &Session, id: u16| s.game().player(id).map(|p| p.entity.tile());
    let index = p.game(ann)?.pid;
    p.until("seeing each other", bob, 5, |s, _| find(s, index).is_some())?;
    let mut walked = 0;
    for (dx, dz) in [(6, 0), (-3, 5), (5, -7), (-6, -4), (0, 0)] {
        if p.walk(ann, 3222 + dx, 3218 + dz)? {
            walked += 1;
            p.same_place(ann)?;
        }
    }
    let here = p.game(ann)?.me.entity.tile();
    if walked < 4 {
        return Err(format!("only {walked} walks were possible").into());
    }
    p.until("seeing the other arrive", bob, 3, |s, _| find(s, index) == Some(here))?;

    const TEXT: &str = "Hello there, 2 + 2 = 4!";
    let sender = p.game(bob)?.me.name().to_owned();
    p.act(ann, |_| ())?;
    p.act(bob, |s| s.say(TEXT))?;
    let heard = |m: &Message| matches!(m.kind, MessageKind::Public | MessageKind::StaffPublic(_)) && m.sender == sender && m.text == TEXT;
    p.until("chat", ann, 5, |_, m| m.iter().any(heard))
}

fn items(p: &mut Player, id: SessionId, _: &str) -> Result {
    p.go(id, 0, 3235, 3222)?;
    p.act(id, |s| s.command("give coins 1234"))?;
    p.until("coins", id, 5, |s, _| count(s.game(), COINS) == 1234)?;
    let from = slot(p.game(id)?, COINS).ok_or("no slot")?;
    p.act(id, |s| s.inv_move(INVENTORY, from, 20, false, false))?;
    p.act(id, |s| s.command("give bread"))?;
    p.until("bread", id, 5, |s, _| count(s.game(), BREAD) == 2)?;
    if slot(p.game(id)?, COINS) != Some(20) {
        return Err("the server did not keep the coins in slot 20".into());
    }
    let coins_here = |s: &Session| s.game().ground_items.iter().find(|i| i.id == COINS && i.count == 1234).copied();
    p.act(id, |s| s.use_held(INVENTORY, 20, Verb::Op(5)))?;
    p.until("drop", id, 5, |s, _| count(s.game(), COINS) == 0 && coins_here(s).is_some())?;
    let lying = p.driver.session(id).and_then(coins_here).ok_or("no coins")?;
    p.walk(id, lying.x + 3, lying.z)?;
    p.act(id, |s| s.use_ground_item(lying.x, lying.z, COINS, Verb::Op(3)))?;
    p.until("pick up", id, 15, |s, _| count(s.game(), COINS) == 1234 && coins_here(s).is_none())?;

    let bread = slot(p.game(id)?, BREAD).ok_or("no bread")?;
    p.act(id, |s| s.use_held(INVENTORY, bread, Verb::Op(1)))?;
    p.until("eating", id, 5, |s, _| count(s.game(), BREAD) == 1 && s.game().me.entity.current_anim(s.cycle()).is_some())
}

fn talk(p: &mut Player, id: SessionId, _: &str) -> Result {
    p.go(id, 0, 3220, 3225)?;
    p.talk_to(id, "Hans")?;
    let first = p.game(id)?.ui.chat;
    p.act(id, Session::resume_chat)?;
    p.until("next page", id, 10, |s, _| s.game().ui.chat != first)
}

fn reconnect(p: &mut Player, id: SessionId, _: &str) -> Result {
    p.act(id, |s| s.command("give coins 77"))?;
    p.until("coins", id, 5, |s, _| count(s.game(), COINS) == 77)?;
    p.driver.disconnect(id);
    if p.driver.session(id).is_some_and(Session::is_in_game) {
        return Err("still in game without a connection".into());
    }
    p.until("reconnect", id, 40, |s, _| s.is_in_game())?;
    p.same_place(id)?;
    if count(p.game(id)?, COINS) == 77 { Ok(()) } else { Err("lost the inventory while reconnecting".into()) }
}

fn travel(p: &mut Player, id: SessionId, _: &str) -> Result {
    // Along the road north of Lumbridge, far enough for the server to send a new build area.
    p.go(id, 0, 3232, 3230)?;
    let base = p.game(id)?.base;
    for z in (3240..3300).step_by(12) {
        for x in [3238, 3235, 3241, 3230] {
            if p.walk(id, x, z)? {
                break;
            }
        }
        if p.game(id)?.base != base {
            p.until("new surroundings", id, 5, |s, _| s.game().scene.is_some())?;
            p.same_place(id)?;
            return Ok(());
        }
    }
    Err("never left the first build area".into())
}

/// Finds a closed door nearby that blocks the way, opens it and goes through.
fn door(p: &mut Player, id: SessionId, _: &str) -> Result {
    p.go(id, 0, 3230, 3235)?;
    let session = p.driver.session(id).ok_or("no session")?;
    let (game, config) = (session.game(), &session.assets().config);
    let (px, pz) = game.me.entity.tile();
    let mut doors: Vec<_> = game
        .locs()
        .filter(|l| l.shape == 0 && config.locs[l.id as usize].op[0].as_deref() == Some("Open"))
        .map(|l| ((l.x - px).abs().max((l.z - pz).abs()), l))
        .collect();
    doors.sort_by_key(|d| d.0);
    // Doors that were opened stay open for a while, so there may be none left nearby soon after another check.
    for (_, d) in doors.into_iter().take(4) {
        if !p.act(id, |s| s.use_loc(d.x, d.z, d.id, Verb::Op(1)))? {
            continue;
        }
        let opened = p.until("door", id, 25, |s, _| s.game().find_loc(d.x, d.z, d.id).is_none());
        if opened.is_err() {
            continue;
        }
        // The two tiles that the door used to separate.
        let (ox, oz) = [(-1, 0), (0, 1), (1, 0), (0, -1)][d.angle as usize & 3];
        for (x, z) in [(d.x, d.z), (d.x + ox, d.z + oz), (d.x, d.z)] {
            p.act(id, |s| s.walk_to(x, z, false))?;
            p.until("walking through the door", id, 10, |s, _| s.game().me.entity.tile() == (x, z))?;
            p.same_place(id)?;
        }
        return Ok(());
    }
    Err("no door could be opened".into())
}
