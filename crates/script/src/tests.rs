use super::*;
use lc_cache::{Archives, Assets};
use lc_client::{Credentials, Options};
use std::{cell::RefCell, fs, path::Path, sync::Arc};

type Outputs = Rc<RefCell<Vec<Output>>>;

struct Fixture {
    session: Session,
    shared: Rc<Shared>,
}

/// A session that has not seen anything, which is enough for what is about Lua only.
fn fixture() -> Option<Fixture> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.harness/engine/data/pack/client");
    let get = |name| fs::read(dir.join(name)).map_err(|_| eprintln!("skipped: no {name} in {}", dir.display())).ok();
    let archives = Archives { checksums: [0; 9], config: get("config")?, interface: get("interface")?, versionlist: get("versionlist")? };
    let credentials = Credentials { username: "test".into(), password: "test".into() };
    let session = Session::new(Arc::new(Assets::new(archives).unwrap()), credentials, Options::default());
    Some(Fixture { session, shared: Rc::default() })
}

impl Fixture {
    fn bot(&self, name: &str, script: Option<&str>) -> (Bot, Outputs) {
        let outputs = Outputs::default();
        let out = outputs.clone();
        let mut bot = Bot::new(self.shared.clone(), name, script.map(|s| ("test.lua", s)), move |o| out.borrow_mut().push(o)).unwrap();
        bot.status = Status::Running;
        (bot, outputs)
    }

    fn tick(&mut self, bot: &mut Bot, count: usize) {
        for _ in 0..count {
            bot.handle(&mut self.session, &Event::Tick);
        }
    }
}

fn printed(outputs: &Outputs) -> Vec<String> {
    outputs.borrow_mut().drain(..).map(|o| match o { Output::Print(t) => t, Output::Result(id, r) => format!("{id}: {r:?}") }).collect()
}

#[test]
fn scripts_wait_for_ticks() {
    let Some(mut f) = fixture() else { return };
    let (mut bot, out) = f.bot("a", Some("print(1) sdk.waitForTicks(2) print(2) spawn(function() sdk.waitForTicks(1) print('side') end) sdk.waitForTicks(3) print(3)"));
    f.tick(&mut bot, 1);
    assert_eq!(printed(&out), ["1"]);
    f.tick(&mut bot, 1);
    assert_eq!(printed(&out), Vec::<String>::new());
    f.tick(&mut bot, 3);
    assert_eq!(printed(&out), ["2", "side"]);
    assert_eq!(bot.status(), &Status::Running);
    f.tick(&mut bot, 1);
    assert_eq!((printed(&out), bot.status()), (vec!["3".to_owned()], &Status::Done));
}

#[test]
fn mistakes_end_scripts_with_a_place() {
    let Some(mut f) = fixture() else { return };
    let mut fails = |source: &str| {
        let (mut bot, _) = f.bot("a", Some(source));
        f.tick(&mut bot, 3);
        match bot.status() { Status::Failed(why) => why.clone(), other => panic!("{source}: {other:?}") }
    };
    let why = fails("local x\nsdk.waitForTicks(1)\nx.y = 1");
    assert!(why.contains("test.lua:3") && !why.contains("prelude:"), "{why}");
    assert!(fails("while true do end").contains("too long"));
    assert!(fails("while true do pcall(function() while true do end end) end").contains("too long"));
    assert!(fails("string.gsub('x', 'x', function() while true do end end)").contains("too long"));
    assert!(fails("local t = {} while true do t[#t + 1] = ('x'):rep(1000) .. #t end").contains("memory"));
    assert!(fails("sdk.findNearbyNpc('(((')").contains("pattern"));
    assert!(fails("sdk.findNearbyNpc(5)").contains("must be a string"));
    for unsafe_name in ["io", "os", "package", "require", "debug", "dofile", "loadfile"] {
        assert!(fails(&format!("{unsafe_name}.x()")).contains("nil value"), "{unsafe_name}");
    }
    assert!(Bot::new(f.shared.clone(), "a", Some(("x.lua", "local = 1")), drop).is_err_and(|e| e.contains("x.lua:1")));
}

#[test]
fn bots_talk() {
    let Some(mut f) = fixture() else { return };
    let (mut a, out_a) = f.bot("a", Some("
        print(table.concat(bots.list(), ' '), bots.send('b', { n = 1, list = { 'x', 2.5 } }), bots.send('nobody', 1), bots.send(nil, 'all'))
        print(show(bots.receive(5000).message))
        print(bots.claim('tree', 'a'), bots.get('tree'))"));
    let (mut b, out_b) = f.bot("b", Some("
        on('mail', function(m) print('heard', m.from) end)
        local m = bots.receive(5000, function(m) return type(m.message) == 'table' end)
        print(show(m)) bots.send(m.from, m.message.list) sdk.waitForTicks(2)
        print(bots.claim('tree', 'b'), bots.claim('tree', 'b', 'a'), bots.get('tree'))
        print(pcall(bots.send, 'a', print))"));
    for _ in 0..6 {
        f.tick(&mut a, 1);
        f.tick(&mut b, 1);
    }
    assert_eq!(printed(&out_a), ["a b 1 0 1", "{ \"x\", 2.5 }", "true a"]);
    let heard = printed(&out_b);
    assert_eq!(heard[..1], ["{ from = \"a\", message = { list = { \"x\", 2.5 }, n = 1 } }"]);
    assert_eq!(heard[1], "false true b");
    assert!(heard[2].starts_with("false") && heard[2].contains("function cannot go"), "{heard:?}");
    assert!(Bot::new(f.shared.clone(), "a", None, drop).is_err());
    drop(a);
    assert_eq!(f.shared.bus.names(), ["b"]);
}

#[test]
fn agents_run_code_in_bots() {
    let Some(mut f) = fixture() else { return };
    let (mut bot, out) = f.bot("a", None);
    bot.eval(1, "1 + 1, 'two'").unwrap();
    bot.eval(2, "count = 5 sdk.waitForTicks(2) return { count = count }").unwrap();
    bot.eval(3, "nothing.here").unwrap();
    assert!(bot.eval(4, "for").is_err());
    f.tick(&mut bot, 1);
    let first = printed(&out);
    assert_eq!(first[0], "1: Ok(\"2\\n\\\"two\\\"\")");
    assert!(first[1].starts_with("3: Err") && first[1].contains("eval:1"), "{first:?}");
    f.tick(&mut bot, 2);
    assert_eq!(printed(&out), ["2: Ok(\"{ count = 5 }\")"]);
    bot.eval(5, "spawn(function() error('oops') end)").unwrap();
    bot.eval(6, "while true do sdk.waitForTicks(1) print('on') end").unwrap();
    f.tick(&mut bot, 2);
    assert!(printed(&out).iter().any(|l| l.contains("oops")));
    bot.stop().unwrap();
    printed(&out);
    f.tick(&mut bot, 3);
    assert_eq!((printed(&out), bot.status()), (vec![], &Status::Running));
}
