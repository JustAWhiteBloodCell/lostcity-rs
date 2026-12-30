//! Does what the world orders: keeps saves, and tells the other servers.

use crate::{
    Result, date,
    files::Saves,
    friend::{to_server, to_world},
    link::Link,
    login::answer,
    metrics::Metrics,
    runner::ToWorld,
    service::{Fields, complain},
};
use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use lc_io::text::to_userhash;
use lc_server::{
    config::Config,
    home::{Content, Home},
    now,
    orders::{Order, Relay},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};
use tokio::{sync::{mpsc, oneshot}, time::timeout};

/// Where accounts are kept.
enum Accounts {
    Server(Link),
    /// Without a login server, everybody can take any name, and saves are kept here.
    Files(Saves),
}

pub struct Clerk {
    config: Arc<Config>,
    home: Arc<Home>,
    accounts: Accounts,
    friends: Option<Link>,
    logger: Option<Link>,
    world: Sender<ToWorld>,
    metrics: Arc<Metrics>,
    /// Hears about the content whenever it was loaded again.
    loaded: Box<dyn Fn(&Content) + Send + Sync>,
}

/// Somebody who wants to play.
pub struct Attempt<'a> {
    pub name: &'a str,
    pub password: &'a str,
    pub uid: i32,
    pub session: &'a str,
    pub address: &'a str,
    pub reconnecting: bool,
    pub is_here: bool,
}

/// What came of that.
pub enum Verdict {
    /// What the login server answered instead of letting them in.
    No(i64, Value),
    Yes { save: Vec<u8>, staff: i32, members: bool, messages: i32, muted_until: Option<i64> },
}

/// How long somebody waits to hear whether they can play.
const PATIENCE: Duration = Duration::from_secs(10);

/// Developers can do everything, and everybody is one in a world that is no live one.
const DEVELOPER: i32 = 4;

impl Clerk {
    pub fn new(config: Arc<Config>, home: Arc<Home>, world: Sender<ToWorld>, metrics: Arc<Metrics>, loaded: impl Fn(&Content) + Send + Sync + 'static) -> Arc<Self> {
        let (node, profile) = (config.node, config.profile.clone());
        let accounts = if config.login {
            // Whoever it thinks is here cannot be, as this world only starts. Later that would be wrong.
            let first = AtomicBool::new(true);
            let hello = {
                let profile = profile.clone();
                move || {
                    let new = first.swap(false, Ordering::Relaxed);
                    new.then(|| json!({"type": "world_startup", "nodeId": node, "nodeTime": now(), "profile": profile})).into_iter().collect()
                }
            };
            Accounts::Server(Link::new("login", &config.login_host, config.login_port, hello, |_| Ok(())))
        } else {
            Accounts::Files(Saves::new(&home.engine))
        };
        let friends = config.friend.then(|| {
            let (told, back) = (world.clone(), world.clone());
            let hello = move || {
                let _ = back.send(ToWorld::MeetFriends);
                vec![json!({"type": to_server::CONNECT, "world": node, "profile": profile})]
            };
            let heard = move |message: Value| {
                if let Some(message) = heard_friends(&message)? {
                    let _ = told.send(message);
                }
                Ok(())
            };
            Link::new("friend", &config.friend_host, config.friend_port, hello, heard)
        });
        let logger = config.logger.then(|| Link::new("logger", &config.logger_host, config.logger_port, Vec::new, |_| Ok(())));
        Arc::new(Clerk { config, home, accounts, friends, logger, world, metrics, loaded: Box::new(loaded) })
    }

    /// Asks whether somebody can play.
    pub async fn admit(&self, who: Attempt<'_>) -> Result<Verdict> {
        let Attempt { name, password, uid, session, address, reconnecting, is_here } = who;
        let config = &self.config;
        let developer = !config.production;
        let link = match &self.accounts {
            Accounts::Server(link) => link,
            Accounts::Files(saves) => {
                let save = saves.read(&config.profile, name).await?.unwrap_or_default();
                return Ok(Verdict::Yes { save, staff: if developer { DEVELOPER } else { 0 }, members: config.members, messages: 0, muted_until: None });
            }
        };
        let asked = link.ask(json!({
            "type": "player_login",
            "nodeId": config.node,
            "nodeTime": now(),
            "nodeMembers": config.members,
            "profile": config.profile,
            "socket": session,
            "remoteAddress": address,
            "uid": uid,
            "username": name,
            "password": password,
            "reconnecting": reconnecting,
            "hasSave": is_here,
        }), 6 * PATIENCE);
        let (sender, reply) = oneshot::channel();
        let (link, leave) = (link.clone(), json!({"type": "player_force_logout", "profile": config.profile, "username": name}));
        tokio::spawn(async move {
            let reply = asked.await;
            let is_new = reply.as_ref().is_ok_and(|r| matches!(r["response"].as_i64(), Some(answer::OK | answer::NEW)));
            // If nobody waits for this any more, they are not in the game, whatever the login server now thinks.
            if sender.send(reply).is_err() && is_new {
                link.send(leave);
            }
        });
        let reply = timeout(PATIENCE, reply).await.map_err(|_| "the login server does not answer")???;
        let response = reply.int("response")?;
        if !matches!(response, answer::OK | answer::BACK | answer::NEW) {
            return Ok(Verdict::No(response, reply));
        }
        let muted = &reply["muted_until"];
        let truth = |v: &Value| v.as_bool().or_else(|| Some(v.as_i64()? != 0));
        Ok(Verdict::Yes {
            save: reply["save"].as_str().map(|s| BASE64.decode(s)).transpose()?.unwrap_or_default(),
            staff: if developer { DEVELOPER } else { reply["staffmodlevel"].as_i64().unwrap_or(0) as i32 },
            // The original forgets to say so for new accounts, which are always members on a members' world.
            members: truth(&reply["members"]).unwrap_or(config.members),
            messages: reply["messageCount"].as_i64().unwrap_or(0) as i32,
            muted_until: muted.as_i64().or_else(|| date::parse(muted.as_str()?)),
        })
    }

    /// Works off the orders of the world until there is no more world.
    pub async fn run(self: Arc<Self>, mut orders: mpsc::UnboundedReceiver<Vec<Order>>) {
        // Files are written one after the other, so that a later save never comes first. Nothing else waits for that.
        let (to_files, files) = mpsc::unbounded_channel();
        let writer = tokio::spawn(self.clone().keep_files(files));
        while let Some(orders) = orders.recv().await {
            let (mut logs, mut wealth) = (Vec::new(), Vec::new());
            for order in orders {
                match order {
                    Order::Session { session, coord, kind, text } => {
                        logs.push(json!({"session_uuid": session, "timestamp": now(), "coord": coord, "event": text, "event_type": kind}));
                    }
                    Order::Wealth(w) => {
                        let mut event = json!({
                            "session_uuid": w.session,
                            "timestamp": now(),
                            "coord": w.coord,
                            "event_type": w.kind,
                            "account_items": w.items,
                            "account_value": w.value,
                        });
                        if w.recipient.is_some() {
                            event["recipient_session"] = json!(w.recipient);
                            event["recipient_items"] = json!(w.recipient_items);
                            event["recipient_value"] = json!(w.recipient_value);
                        }
                        wealth.push(event);
                    }
                    Order::Rescue { name, save } => Saves::new(&self.home.engine).rescue(&self.config.profile, &name, &save).await,
                    Order::Reload { clear_shops } => self.clone().reload(clear_shops),
                    order @ (Order::Autosave { .. } | Order::Logout { .. }) if matches!(self.accounts, Accounts::Files(_)) => {
                        let _ = to_files.send(order);
                    }
                    order => self.pass_on(order),
                }
            }
            self.metrics.events(logs.len());
            if let Some(logger) = &self.logger {
                let (world, profile) = (self.config.node, &self.config.profile);
                if !logs.is_empty() {
                    logger.send(json!({"type": "session_log", "world": world, "profile": profile, "logs": logs}));
                }
                if !wealth.is_empty() {
                    logger.send(json!({"type": "wealth_event", "world": world, "profile": profile, "events": wealth}));
                }
            }
        }
        drop(to_files);
        let _ = writer.await;
    }

    async fn keep_files(self: Arc<Self>, mut orders: mpsc::UnboundedReceiver<Order>) {
        let Accounts::Files(saves) = &self.accounts else { return };
        while let Some(order) = orders.recv().await {
            let (Order::Autosave { name, save } | Order::Logout { name, save }) = &order else { continue };
            let written = saves.write(&self.config.profile, name, save).await;
            if let Err(e) = &written {
                eprintln!("{e}");
            }
            if matches!(order, Order::Logout { .. }) {
                let _ = self.world.send(ToWorld::Left { name: name.clone(), saved: written.is_ok() });
            }
        }
    }

    /// Reads the content again. The world goes on in the meantime.
    fn reload(self: Arc<Self>, clear_shops: bool) {
        tokio::task::spawn_blocking(move || match self.home.content(&self.config) {
            Ok(content) => {
                (self.loaded)(&content);
                let _ = self.world.send(ToWorld::Loaded { content: Box::new(content), clear_shops });
            }
            Err(e) => {
                eprintln!("Could not load the content again: {e}");
                if self.config.debug {
                    let _ = self.world.send(ToWorld::Relay(Relay::Broadcast { text: "There was an issue while reloading scripts.".into() }));
                }
            }
        });
    }

    fn pass_on(&self, order: Order) {
        let config = &self.config;
        let account = |mut message: Value| {
            if let Accounts::Server(link) = &self.accounts {
                message["nodeId"] = config.node.into();
                message["nodeTime"] = now().into();
                message["profile"] = config.profile.as_str().into();
                link.send(message);
            }
        };
        let friend = |kind: i64, name: &str, mut message: Value| {
            if let Some(link) = &self.friends {
                message["type"] = kind.into();
                message["world"] = config.node.into();
                message["username37"] = to_userhash(name).to_string().into();
                link.send(message);
            }
        };
        let other = |other: i64| json!({"targetUsername37": other.to_string()});
        match order {
            Order::Autosave { name, save } => account(json!({"type": "player_autosave", "username": name, "save": BASE64.encode(save)})),
            Order::Logout { name, save } => {
                let Accounts::Server(link) = &self.accounts else { return };
                let answer = link.ask(json!({
                    "type": "player_logout",
                    "nodeId": config.node,
                    "nodeTime": now(),
                    "profile": config.profile,
                    "username": name,
                    "save": BASE64.encode(save),
                }), PATIENCE);
                let world = self.world.clone();
                tokio::spawn(async move {
                    let saved = answer.await.is_ok_and(|a| a["response"] == 0);
                    let _ = world.send(ToWorld::Left { name, saved });
                });
            }
            Order::ForceLogout { name } => account(json!({"type": "player_force_logout", "username": name})),
            Order::Ban { staff, name, until } => account(json!({"type": "player_ban", "staff": staff, "username": name, "until": date::to_iso(until)})),
            Order::Mute { staff, name, until } => account(json!({"type": "player_mute", "staff": staff, "username": name, "until": date::to_iso(until)})),
            Order::FriendLogin { name, private, staff } => friend(to_server::LOGIN, &name, json!({"privateChat": private, "staffLvl": staff})),
            Order::FriendLogout { name } => friend(to_server::LOGOUT, &name, json!({})),
            Order::FriendAdd { name, other: o } => friend(to_server::ADD_FRIEND, &name, other(o)),
            Order::FriendRemove { name, other: o } => friend(to_server::REMOVE_FRIEND, &name, other(o)),
            Order::IgnoreAdd { name, other: o } => friend(to_server::ADD_IGNORE, &name, other(o)),
            Order::IgnoreRemove { name, other: o } => friend(to_server::REMOVE_IGNORE, &name, other(o)),
            Order::ChatMode { name, private } => friend(to_server::CHAT_MODE, &name, json!({"privateChat": private})),
            Order::PrivateChat { name, staff, id, other: o, text, coord } => {
                let mut message = other(o);
                message["profile"] = config.profile.as_str().into();
                message["nodeTime"] = now().into();
                message["staffLvl"] = staff.into();
                message["pmId"] = id.into();
                message["chat"] = text.into();
                message["coord"] = coord.into();
                friend(to_server::PRIVATE_CHAT, &name, message);
            }
            Order::PublicChat { session, coord, text } => {
                if let Some(link) = &self.friends {
                    link.send(json!({
                        "type": to_server::PUBLIC_CHAT,
                        "nodeId": config.node,
                        "profile": config.profile,
                        "nodeTime": now(),
                        "session_uuid": session,
                        "coord": coord,
                        "chat": text,
                    }));
                }
            }
            Order::Report { session, coord, offender, reason } => {
                if let Some(link) = &self.logger {
                    link.send(json!({
                        "type": "report",
                        "world": config.node,
                        "profile": config.profile,
                        "session_uuid": session,
                        "timestamp": now(),
                        "coord": coord,
                        "offender": offender,
                        "reason": reason,
                    }));
                }
            }
            Order::InputTrack { session, data } => {
                if let Some(link) = &self.logger {
                    link.send(json!({"type": "input_track", "session_uuid": session, "timestamp": now(), "buf": BASE64.encode(data)}));
                }
            }
            // These were taken care of before.
            Order::Rescue { .. } | Order::Session { .. } | Order::Wealth(_) | Order::Reload { .. } => complain("logger", &"an order went astray"),
        }
    }
}

/// What the friend server says, for the world.
fn heard_friends(m: &Value) -> Result<Option<ToWorld>> {
    let name = |v: &Value| v.as_str().and_then(|v| v.parse::<i64>().ok());
    let user = || m.text("username").map(str::to_owned);
    Ok(Some(match m.int("type")? {
        to_world::FRIENDS => {
            let friends = m["friends"].as_array().into_iter().flatten();
            let friends = friends.filter_map(|f| Some((f[0].as_i64().unwrap_or(0) as i32, name(&f[1])?)));
            ToWorld::Friends { of: m.name("username37")?, friends: friends.collect() }
        }
        to_world::IGNORES => ToWorld::Ignores { of: m.name("username37")?, ignored: m["ignored"].as_array().into_iter().flatten().filter_map(name).collect() },
        to_world::PRIVATE_CHAT => ToWorld::Whisper {
            from: m.name("username37")?,
            staff: m["staffLvl"].as_i64().unwrap_or(0) as i32,
            id: m.int("pmId")? as i32,
            to: m.name("targetUsername37")?,
            text: m.text("chat")?.into(),
        },
        to_world::MUTE => {
            let until = &m["muted_until"];
            ToWorld::Relay(Relay::Mute { name: user()?, until: until.as_i64().or_else(|| date::parse(until.as_str()?)) })
        }
        to_world::KICK => ToWorld::Relay(Relay::Kick { name: user()? }),
        to_world::SHUTDOWN => ToWorld::Relay(Relay::Shutdown { ticks: m.int("duration")? as i32 }),
        to_world::BROADCAST => ToWorld::Relay(Relay::Broadcast { text: m.text("message")?.into() }),
        to_world::TRACK => ToWorld::Relay(Relay::Track { name: user()?, on: m["state"] == true }),
        to_world::RELOAD => ToWorld::Relay(Relay::Reload),
        // Logins end by themselves here when nobody answers.
        to_world::CLEAR_LOGINS => return Ok(None),
        to_world::CLEAR_LOGOUTS => ToWorld::Relay(Relay::ClearLogouts),
        to_world::QUEUE_SCRIPT => ToWorld::Relay(Relay::QueueScript { script: m.text("scriptName")?.into(), name: user()? }),
        other => return Err(format!("nobody knows {other}").into()),
    }))
}

/// Loads the content, unless the original has not built it yet.
pub fn first_content(home: &Home, config: &Config) -> Result<Content> {
    let missing = |file: &Path| format!("{} is missing. The content has to be built first, by the original server: run `npm run build` in its folder.", file.display());
    let scripts = home.paths.pack.join("server/script.dat");
    if !scripts.is_file() {
        return Err(missing(&scripts).into());
    }
    home.content(config)
}
