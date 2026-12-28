//! Characters played by scripts, without a window: only their packets cost anything.

use crate::{Result, account, shot::{Studio, png}, swarm::usage};
use lc_client::{Event, Session};
use lc_net::{Driver, Files, Link, SessionId, World};
use lc_script::{Bot, Output, Shared, Status};
use lc_view::{HEIGHT, WIDTH};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fs,
    rc::Rc,
    time::{Duration, Instant},
};

pub struct Member {
    pub name: String,
    pub bot: Bot,
    said: Rc<RefCell<VecDeque<Output>>>,
}

impl Member {
    /// Takes the oldest thing that the script said.
    pub fn hear(&self) -> Option<Output> {
        self.said.borrow_mut().pop_front()
    }
}

/// The server sends to everyone within a few of these, and nobody watches the screen.
const GATHER: Duration = Duration::from_millis(10);

pub struct Fleet {
    pub driver: Driver,
    pub members: BTreeMap<SessionId, Member>,
    shared: Rc<Shared>,
    /// Game ticks that scripts were there for, all added up.
    pub ticks: u64,
    world: World,
    files: Files,
    studios: HashMap<SessionId, Studio>,
    pictures: u32,
}

impl Fleet {
    pub fn new(world: &World, files: &Files, mut driver: Driver) -> Self {
        driver.gather(GATHER);
        let (world, files) = (world.clone(), files.clone());
        Fleet { driver, members: BTreeMap::new(), shared: Rc::new(Shared::new(crate::rules().clone())), ticks: 0, world, files, studios: HashMap::new(), pictures: 0 }
    }

    /// Draws what a player would see now, as a PNG file.
    pub fn picture(&mut self, id: SessionId) -> Result<Vec<u8>> {
        let assets = self.driver.assets().clone();
        if !self.studios.contains_key(&id) {
            self.studios.insert(id, Studio::new(&self.world, &self.files, &self.driver)?);
        }
        // Only what is drawn needs to be animated.
        self.driver.animate(id, true);
        self.turn(Duration::from_millis(50))?;
        let pixels = match (self.studios.get_mut(&id), self.driver.session_mut(id).filter(|s| s.is_in_game())) {
            (Some(studio), Some(session)) => studio.draw(&assets, |v| v.draw(session).to_vec()),
            _ => Err("not in the game".into()),
        };
        self.driver.animate(id, false);
        Ok(png(WIDTH, HEIGHT, &pixels?))
    }

    /// Draws a picture that a script asked for, and tells it where that is.
    pub fn deliver_picture(&mut self, id: SessionId) {
        let drawn = self.picture(id);
        let Some(member) = self.members.get(&id) else { return };
        self.pictures += 1;
        let file = format!("screenshots/{}-{}.png", member.name, self.pictures);
        let saved = drawn.and_then(|png| {
            fs::create_dir_all("screenshots")?;
            Ok(fs::write(&file, png)?)
        });
        member.bot.picture(saved.map_or_else(|e| format!("error: {e}"), |()| file));
    }

    /// Logs a character in to be played by a script, given as its file name and contents.
    pub fn add(&mut self, name: &str, script: Option<(&str, &str)>) -> Result<SessionId> {
        let said = Rc::new(RefCell::new(VecDeque::new()));
        let to = said.clone();
        let bot = Bot::new(self.shared.clone(), name, script, move |output| to.borrow_mut().push_back(output))?;
        let (credentials, options) = account(name.to_owned());
        let id = self.driver.add(credentials, options);
        self.members.insert(id, Member { name: name.to_owned(), bot, said });
        Ok(id)
    }

    /// Passes on what happens to the scripts, or waits until `timeout` for something to happen.
    /// Returns those that something happened to.
    pub fn turn(&mut self, timeout: Duration) -> Result<Vec<SessionId>> {
        let touched = self.driver.turn(timeout)?;
        for &id in &touched {
            let Some(session) = self.driver.session_mut(id) else { continue };
            match self.members.get_mut(&id) {
                Some(member) => while let Some(event) = session.next_event() {
                    self.ticks += (event == Event::Tick) as u64;
                    member.bot.handle(session, &event);
                },
                None => while session.next_event().is_some() {},
            }
        }
        Ok(touched)
    }

    /// Why a character is not coming back, if so.
    pub fn lost(&self, id: SessionId) -> Option<String> {
        match self.driver.link(id) {
            Some(Link::Closed(why)) => Some(why.to_string()),
            Some(_) => None,
            None => Some("gone".into()),
        }
    }

    /// Logs characters out, as they would otherwise stay in the world for a minute.
    pub fn log_out(&mut self, ids: &[SessionId]) -> Result<()> {
        for &id in ids {
            if let Some(session) = self.driver.session_mut(id).filter(|s| s.is_in_game()) {
                session.logout();
            }
        }
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end && ids.iter().any(|&id| self.driver.session(id).is_some_and(Session::is_in_game)) {
            self.turn(Duration::from_millis(50))?;
        }
        for &id in ids {
            self.members.remove(&id);
            self.studios.remove(&id);
            self.driver.remove(id);
        }
        Ok(())
    }
}

/// Plays characters by one script until it ends for all of them.
pub fn run(world: &World, files: &Files, driver: Driver, file: &str, names: &[&str]) -> Result {
    let source = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let (bare, _) = usage();
    let mut fleet = Fleet::new(world, files, driver);
    for name in names {
        fleet.add(name, Some((file, &source)))?;
    }
    let mut failed = 0;
    let mut waiting: BTreeSet<_> = fleet.members.keys().copied().collect();
    // Logging in costs far more than playing, so what counts starts when everyone is in.
    let mut begin = None;
    let (mut cost, mut most) = (String::new(), bare);
    while !fleet.members.is_empty() {
        let touched = fleet.turn(Duration::from_millis(200))?;
        let (mut ended, mut posing) = (Vec::new(), Vec::new());
        for id in touched {
            let Some(member) = fleet.members.get(&id) else { continue };
            if *member.bot.status() != Status::Waiting {
                waiting.remove(&id);
            }
            while let Some(output) = member.hear() {
                match output {
                    Output::Print(line) => println!("{}: {line}", member.name),
                    Output::Doing(what) => println!("{}: is now: {what}", member.name),
                    Output::Picture => posing.push(id),
                    Output::Result(..) => {}
                }
            }
            let end = match member.bot.status() {
                Status::Done => Some(Ok(())),
                Status::Failed(why) => Some(Err(why.clone())),
                Status::Waiting | Status::Running => fleet.lost(id).map(Err),
            };
            if let Some(end) = end {
                if let Err(why) = end {
                    eprintln!("{}: {why}", member.name);
                    failed += 1;
                }
                waiting.remove(&id);
                ended.push(id);
            }
        }
        posing.into_iter().for_each(|id| fleet.deliver_picture(id));
        if begin.is_none() && waiting.is_empty() {
            begin = Some((fleet.ticks, usage().1));
        }
        // Measured for as long as most of them play.
        if let (false, true, Some((ticks, cpu))) = (ended.is_empty(), 2 * fleet.members.len() > names.len(), begin) {
            let (rss, now) = usage();
            most = most.max(rss);
            let each = (now - cpu).as_secs_f64() * 1e6 / (fleet.ticks - ticks).max(1) as f64;
            cost = format!("{} bots: {each:.1} us per bot and tick, {} KiB per bot", names.len(), (most - bare) / names.len() as i64);
        }
        if !ended.is_empty() {
            fleet.log_out(&ended)?;
        }
    }
    eprintln!("{cost}");
    if failed == 0 { Ok(()) } else { Err(format!("{failed} of {} scripts failed", names.len()).into()) }
}
