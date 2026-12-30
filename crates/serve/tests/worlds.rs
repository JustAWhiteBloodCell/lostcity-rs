//! Plays on two worlds that share accounts: one for tests, and one as the public would get it.

use lc_client::{Credentials, Event, Failure, Message, MessageKind, Options, Session, Status};
use lc_net::{Driver, Files, Policy, SessionId, World};
use lc_serve::{Options as Differences, Role, args, db::Db, serve};
use lc_server::config::Config;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const INVENTORY: u16 = 3214;
const COINS: u16 = 995;

/// A folder that goes away with the test.
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn free_ports<const N: usize>() -> [u16; N] {
    // All at once, so that they differ.
    let taken = [(); N].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
    taken.map(|t| t.local_addr().unwrap().port())
}

/// Everybody who plays on one of the worlds.
struct Players {
    driver: Driver,
    heard: HashMap<SessionId, Vec<Message>>,
}

impl Players {
    fn new(web: u16, game: u16, cache: &Path) -> Self {
        let world = World { host: "127.0.0.1".into(), web_port: web, game_port: game };
        let files = Files::new(cache).unwrap();
        let start = Instant::now();
        let sums = loop {
            match lc_net::load_checksums(&world) {
                Ok(sums) => break sums,
                Err(e) if start.elapsed() > Duration::from_secs(60) => panic!("no world: {e}"),
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        };
        let assets = Arc::new(lc_net::load_assets(&world, &files, sums).unwrap());
        Players { driver: Driver::new(&world, assets, files, Policy::default()).unwrap(), heard: HashMap::new() }
    }

    fn turn(&mut self) {
        for id in self.driver.turn(Duration::from_millis(20)).unwrap() {
            let Some(s) = self.driver.session_mut(id) else { continue };
            while let Some(event) = s.next_event() {
                if let Event::Message(m) = event {
                    self.heard.entry(id).or_default().push(m);
                }
            }
        }
    }

    fn add(&mut self, name: &str, password: &str) -> SessionId {
        self.driver.login(Credentials { username: name.into(), password: password.into() }, Options::default())
    }
    /// What the server says to somebody who wants to play: 2 if they may.
    fn answer(&mut self, name: &str, password: &str) -> (SessionId, u8) {
        let id = self.add(name, password);
        let start = Instant::now();
        loop {
            self.turn();
            match self.driver.session(id).map(Session::status) {
                Some(Status::InGame) => return (id, 2),
                Some(Status::Failed(Failure::Login(e))) => return (id, e.0),
                other => assert!(start.elapsed() < Duration::from_secs(20), "no answer for {name}: {other:?}"),
            }
        }
    }
    fn login(&mut self, name: &str) -> SessionId {
        let (id, answer) = self.answer(name, "secret");
        assert_eq!(answer, 2, "{name} should get in");
        id
    }
    fn act<T>(&mut self, id: SessionId, action: impl FnOnce(&mut Session) -> T) -> T {
        self.heard.entry(id).or_default().clear();
        action(self.driver.session_mut(id).expect("a session"))
    }
    fn logout(&mut self, id: SessionId) {
        let start = Instant::now();
        while *self.driver.session(id).unwrap().status() == Status::InGame {
            assert!(start.elapsed() < Duration::from_secs(20), "cannot log out");
            self.act(id, Session::logout);
            (0..20).for_each(|_| self.turn());
        }
        let traffic = self.driver.session(id).unwrap().traffic();
        assert_eq!(traffic.leftovers, 0);
    }
}

/// Lets both worlds go on until something is so.
fn until(what: &str, a: &mut Players, b: &mut Players, mut done: impl FnMut(&Players, &Players) -> bool) {
    let start = Instant::now();
    while !done(a, b) {
        assert!(start.elapsed() < Duration::from_secs(15), "did not happen: {what}. Heard {:?} and {:?}", a.heard, b.heard);
        a.turn();
        b.turn();
    }
}

fn friend_on(p: &Players, id: SessionId, name: &str) -> Option<u8> {
    let game = p.driver.session(id)?.game();
    game.friends.iter().find(|f| f.name.eq_ignore_ascii_case(name)).map(|f| f.world)
}
fn heard(p: &Players, id: SessionId, text: &str) -> bool {
    p.heard.get(&id).is_some_and(|m| m.iter().any(|m| m.text.contains(text)))
}
fn whispered(p: &Players, id: SessionId, from: &str, text: &str) -> bool {
    let kind = |k| matches!(k, MessageKind::PrivateFrom | MessageKind::StaffPrivateFrom(_));
    p.heard.get(&id).is_some_and(|m| m.iter().any(|m| kind(m.kind) && m.sender.eq_ignore_ascii_case(from) && m.text == text))
}
fn coins(p: &Players, id: SessionId) -> i32 {
    let game = p.driver.session(id).unwrap().game();
    game.ui.inventory(INVENTORY).iter().flatten().filter(|i| i.id == COINS).map(|i| i.count).sum()
}

fn is_out(p: &Players, id: SessionId) -> bool {
    p.driver.session(id).is_none_or(|s| *s.status() != Status::InGame)
}

/// The content that the original server built, if there is any.
fn built() -> Option<PathBuf> {
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.harness/engine");
    if built.join("data/pack/server/script.dat").exists() {
        return built.canonicalize().ok();
    }
    eprintln!("skipped: there is no built content in .harness");
    None
}

fn folder(name: &str) -> Folder {
    Folder(std::env::temp_dir().join(format!("lc-serve-{name}-{}", std::process::id())))
}

/// Makes a folder for a world, with links to the content.
fn home(engine: &Path, built: &Path, mut settings: Value) {
    fs::create_dir_all(engine.join("data/config")).unwrap();
    fs::copy(built.join("data/config/private.pem"), engine.join("data/config/private.pem")).unwrap();
    for part in ["data/pack", "data/raw", "prisma"] {
        std::os::unix::fs::symlink(built.join(part), engine.join(part)).unwrap();
    }
    settings["build"] = json!({"srcDir": built.join("../content")});
    fs::write(engine.join("data/config/world.json"), settings.to_string()).unwrap();
}

fn start(engine: &Path, differences: Differences) -> thread::JoinHandle<()> {
    let engine = engine.to_owned();
    thread::spawn(move || serve(&engine, Role::World, differences).unwrap_or_else(|e| panic!("{e}")))
}

#[test]
fn share_accounts() {
    let Some(built) = built() else { return };
    let folder = folder("shared");
    let [web_a, game_a, manage_a, web_b, game_b, manage_b, login, friend, logger] = free_ports();
    // The worlds have a folder each, as they would on different computers, but only the first is home to accounts.
    let engine = |world: &str, id: u16, ports: [u16; 3], first: bool| {
        let engine = folder.0.join(world);
        home(&engine, &built, json!({
            "easyStartup": first, "website": {"registration": false},
            "web": {"port": ports[0], "managementPort": ports[2]},
            "node": {"id": id, "port": ports[1], "debug": first, "production": !first, "hopTime": 4000, "rateLimitDeviceLogin": 100, "rateLimitAddressLogin": 1000},
            "login": {"enabled": true, "port": login}, "friend": {"enabled": true, "port": friend}, "logger": {"enabled": true, "port": logger},
        }));
        engine
    };
    // Such as {"backend": "mysql", "host": "127.0.0.1", "user": "root", "pass": "password", "name": "a_new_one"}.
    let mysql = std::env::var("LC_TEST_DB").ok().map(|text| serde_json::from_str::<Value>(&text).expect("the settings of a database"));
    let home_a = engine("a", 10, [web_a, game_a, manage_a], true);
    let home_b = engine("b", 11, [web_b, game_b, manage_b], false);
    if let Some(db) = mysql {
        let file = home_a.join("data/config/world.json");
        let mut settings: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        settings["db"] = db;
        fs::write(file, settings.to_string()).unwrap();
        serve(&home_a, Role::Migrate, Differences::default()).unwrap();
    }
    start(&home_a, Differences::default());
    let cache = folder.0.join("cache");
    let mut a = Players::new(web_a, game_a, &cache);
    let world_b = start(&home_b, Differences::default());
    let mut b = Players::new(web_b, game_b, &cache);

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let db = runtime.block_on(Db::open(&Config::load(&home_a).unwrap(), &home_a)).unwrap();
    let change = |sql: &str| assert_eq!(runtime.block_on(db.run(sql, args![])).unwrap(), 1, "{sql}");
    let count = |sql: &str| runtime.block_on(db.rows(sql, args![])).unwrap().len();
    // Both worlds may still be on their way to the login server.
    thread::sleep(Duration::from_secs(2));

    let ann = a.login("ann");
    let bob = b.login("bob");
    assert_eq!(b.answer("ann", "secret").1, 5, "ann is on the other world");
    assert_eq!(a.answer("ann", "wrong").1, 3);

    // Friends find each other, and talk.
    a.act(ann, |s| s.add_friend("bob"));
    until("ann sees bob", &mut a, &mut b, |a, _| friend_on(a, ann, "bob").is_some_and(|w| w > 0));
    b.act(bob, |s| s.add_friend("ann"));
    until("bob sees ann", &mut a, &mut b, |_, b| friend_on(b, bob, "ann").is_some_and(|w| w > 0));
    a.act(ann, |s| s.message_friend("bob", "Hello over there"));
    until("bob hears ann", &mut a, &mut b, |_, b| whispered(b, bob, "ann", "Hello over there"));
    b.act(bob, |s| s.message_friend("ann", "And hello to you"));
    until("ann hears bob", &mut a, &mut b, |a, _| whispered(a, ann, "bob", "And hello to you"));
    assert_eq!(count("SELECT message FROM private_chat"), 2);

    // Who does not want to be seen is not, except by staff, which everybody is on the world for tests.
    a.act(ann, |s| s.set_chat_modes([0, 2, 0]));
    until("ann hides", &mut a, &mut b, |_, b| friend_on(b, bob, "ann") == Some(0));
    a.act(ann, |s| s.set_chat_modes([0, 1, 0]));
    until("ann is there for friends", &mut a, &mut b, |_, b| friend_on(b, bob, "ann").is_some_and(|w| w > 0));
    a.act(ann, |s| s.remove_friend("bob"));
    until("bob is no friend any more", &mut a, &mut b, |_, b| friend_on(b, bob, "ann") == Some(0));
    a.act(ann, |s| s.set_chat_modes([0, 0, 0]));
    until("ann is there for all", &mut a, &mut b, |_, b| friend_on(b, bob, "ann").is_some_and(|w| w > 0));
    a.act(ann, |s| s.add_ignore("bob"));
    until("ann ignores bob", &mut a, &mut b, |_, b| friend_on(b, bob, "ann") == Some(0));

    // Lists and belongings come along to other worlds, though not at once.
    a.act(ann, |s| s.command("give coins 1234"));
    until("coins", &mut a, &mut b, |a, _| coins(a, ann) == 1234);
    a.logout(ann);
    assert_eq!(b.answer("ann", "secret").1, 21, "ann has to wait before changing worlds");
    b.logout(bob);
    let bob = b.login("bob");
    until("bob still has a friend", &mut a, &mut b, |_, b| friend_on(b, bob, "ann") == Some(0));
    thread::sleep(Duration::from_secs(3));
    let ann = b.login("ann");
    until("ann's things", &mut a, &mut b, |_, b| coins(b, ann) == 1234 && b.driver.session(ann).unwrap().game().ignores.len() == 1);

    // The public world has no test commands for its players.
    b.act(ann, |s| s.command("give coins 1"));
    b.logout(ann);
    let ann = b.login("ann");
    until("only her own coins", &mut a, &mut b, |_, b| coins(b, ann) == 1234);

    // Staff keeps order.
    change("INSERT INTO account (username, password) SELECT 'mod', password FROM account WHERE username = 'ann'");
    change("UPDATE account SET staffmodlevel = 3 WHERE username = 'mod'");
    let staff = b.login("mod");
    b.act(staff, |s| s.command("broadcast Mind the gap"));
    until("a broadcast", &mut a, &mut b, |_, b| heard(b, bob, "Mind the gap"));
    b.act(staff, |s| s.command("mute bob 5"));
    until("a mute", &mut a, &mut b, |_, b| heard(b, staff, "has been muted for 5 minutes"));
    let start = Instant::now();
    while count("SELECT id FROM account WHERE username = 'bob' AND muted_until IS NOT NULL") == 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "the mute is not kept");
        b.turn();
    }
    b.act(staff, |s| s.command("kick ann"));
    until("a kick", &mut a, &mut b, |_, b| is_out(b, ann));
    b.act(staff, |s| s.command("ban bob 5"));
    until("a ban", &mut a, &mut b, |_, b| is_out(b, bob));
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(b.answer("bob", "secret").1, 4, "bob is banned");
    change("INSERT INTO ipban (ip) VALUES ('127.0.0.1')");
    assert_eq!(b.answer("cat", "secret").1, 11, "the address is banned");
    change("DELETE FROM ipban");

    // A world that ends takes nobody's things along, and leaves nobody logged in.
    b.act(staff, |s| s.command("reboot"));
    until("the end", &mut a, &mut b, |_, b| is_out(b, staff));
    world_b.join().unwrap();
    assert_eq!(count("SELECT account_id FROM account_login WHERE logged_in <> 0"), 0);
    let boss = {
        change("UPDATE account SET staffmodlevel = 4 WHERE username = 'mod'");
        a.login("mod")
    };
    a.act(boss, |s| s.command("give coins 5"));
    until("coins for staff", &mut a, &mut b, |a, _| coins(a, boss) == 5);
    a.logout(boss);
}

#[test]
fn forget_everything() {
    let Some(built) = built() else { return };
    let folder = folder("ephemeral");
    let engine = folder.0.join("engine");
    let [web, game, web_too, game_too, taken] = free_ports();
    // Someone else has the ports of the settings.
    let others = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
    let [other_web, other_game] = others.each_ref().map(|o| o.local_addr().unwrap().port());
    home(&engine, &built, json!({
        "web": {"port": other_web, "managementPort": taken}, "node": {"port": other_game}, "website": {"registration": true},
        "db": {"backend": "mysql", "port": taken},
    }));
    let listing = || {
        let mut names: Vec<_> = [&engine, &engine.join("data")].iter().flat_map(|f| fs::read_dir(f).unwrap()).map(|e| e.unwrap().path()).collect();
        names.sort();
        names
    };
    let before = listing();
    // Even two at once know nothing of each other.
    let mut worlds = [(web, game), (web_too, game_too)].map(|(web, game)| {
        start(&engine, Differences { ephemeral: true, web_port: Some(web), port: Some(game) });
        Players::new(web, game, &folder.0.join("cache"))
    });
    thread::sleep(Duration::from_secs(2));
    for p in &mut worlds {
        let wait = |what: &str, p: &mut Players, done: &dyn Fn(&Players) -> bool| {
            let start = Instant::now();
            while !done(p) {
                assert!(start.elapsed() < Duration::from_secs(15), "did not happen: {what}. Heard {:?}", p.heard);
                p.turn();
            }
        };
        let ann = p.login("ann");
        assert_eq!(coins(p, ann), 0, "ann is new on each");
        p.act(ann, |s| s.command("give coins 1234"));
        wait("coins", p, &|p| coins(p, ann) == 1234);
        p.logout(ann);
        // While a world runs, it does keep things.
        assert_eq!(p.answer("ann", "wrong").1, 3);
        let ann = p.login("ann");
        wait("the coins again", p, &|p| coins(p, ann) == 1234);
        p.logout(ann);
    }
    assert_eq!(listing(), before, "nothing was written");
}
