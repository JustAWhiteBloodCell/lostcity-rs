//! The friend server: friends, ignored names and private chat across worlds. It also passes on what staff asks of a world.

use crate::{
    Result, args, date,
    db::Db,
    service::{Fields, Peer, Service},
};
use lc_io::text::{from_userhash, to_userhash};
use lc_server::{config::Config, now};
use serde_json::{Value, json};
use sqlx::Row;
use std::{collections::{BTreeMap, HashMap}, sync::Arc};
use tokio::sync::Mutex;

/// What worlds and others send.
pub mod to_server {
    pub const CONNECT: i64 = 0;
    pub const ADD_FRIEND: i64 = 1;
    pub const REMOVE_FRIEND: i64 = 2;
    pub const ADD_IGNORE: i64 = 3;
    pub const REMOVE_IGNORE: i64 = 4;
    pub const LOGIN: i64 = 5;
    pub const LOGOUT: i64 = 6;
    pub const CHAT_MODE: i64 = 7;
    pub const PRIVATE_CHAT: i64 = 8;
    pub const PUBLIC_CHAT: i64 = 9;
    pub const MUTE: i64 = 10;
    pub const KICK: i64 = 11;
    pub const SHUTDOWN: i64 = 12;
    pub const BROADCAST: i64 = 13;
    pub const TRACK: i64 = 14;
    pub const RELOAD: i64 = 15;
    pub const CLEAR_LOGINS: i64 = 16;
    pub const CLEAR_LOGOUTS: i64 = 17;
    pub const QUEUE_SCRIPT: i64 = 18;
}

/// What worlds are told.
pub mod to_world {
    pub const FRIENDS: i64 = 0;
    pub const IGNORES: i64 = 1;
    pub const PRIVATE_CHAT: i64 = 2;
    pub const MUTE: i64 = 3;
    pub const KICK: i64 = 4;
    pub const SHUTDOWN: i64 = 5;
    pub const BROADCAST: i64 = 6;
    pub const TRACK: i64 = 7;
    pub const RELOAD: i64 = 8;
    pub const CLEAR_LOGINS: i64 = 9;
    pub const CLEAR_LOGOUTS: i64 = 10;
    pub const QUEUE_SCRIPT: i64 = 11;
}

/// Who can see somebody online.
const EVERYBODY: i64 = 0;
const FRIENDS: i64 = 1;

const MAX_IGNORES: i64 = 100;

struct Online {
    world: i64,
    private: i64,
    staff: bool,
    friends: Vec<i64>,
    ignores: Vec<i64>,
    since: u64,
}

#[derive(Default)]
struct Everybody {
    worlds: BTreeMap<i64, Peer>,
    players: HashMap<i64, Online>,
    serial: u64,
}

pub struct Friend {
    profile: String,
    db: Arc<Db>,
    all: Mutex<Everybody>,
}

impl Everybody {
    fn sees(&self, viewer: i64, other: i64) -> bool {
        let Some(o) = self.players.get(&other) else { return false };
        if self.players.get(&viewer).is_some_and(|v| v.staff) {
            return true;
        }
        !o.ignores.contains(&viewer) && (o.private == EVERYBODY || o.private == FRIENDS && o.friends.contains(&viewer))
    }
    fn world_seen(&self, viewer: i64, other: i64) -> i64 {
        if self.sees(viewer, other) { self.players[&other].world } else { 0 }
    }
    fn tell(&self, player: i64, message: Value) {
        if let Some(world) = self.players.get(&player).and_then(|p| self.worlds.get(&p.world)) {
            world.send(message);
        }
    }
    fn tell_where(&self, viewer: i64, others: &[i64]) {
        let friends: Vec<_> = others.iter().map(|&o| json!([self.world_seen(viewer, o), o.to_string()])).collect();
        self.tell(viewer, json!({"type": to_world::FRIENDS, "username37": viewer.to_string(), "friends": friends}));
    }
    /// Tells everybody who has this one as a friend.
    fn tell_followers(&self, name: i64) {
        for (&follower, _) in self.players.iter().filter(|(_, p)| p.friends.contains(&name)) {
            self.tell_where(follower, &[name]);
        }
    }
    /// All friends. Those who are online come first, by world.
    fn tell_all_friends(&self, name: i64) {
        let Some(p) = self.players.get(&name) else { return };
        let mut friends = p.friends.clone();
        friends.sort_by_key(|&f| match self.world_seen(name, f) {
            0 => (i64::MAX, 0),
            world => (world, self.players[&f].since),
        });
        self.tell_where(name, &friends);
    }
}

fn private(mode: &Value) -> i64 {
    mode.as_i64().filter(|m| (0..=2).contains(m)).unwrap_or(EVERYBODY)
}

impl Friend {
    pub fn new(config: &Config, db: Arc<Db>) -> Arc<Self> {
        Arc::new(Friend { profile: config.profile.clone(), db, all: Mutex::default() })
    }

    async fn names(&self, sql: &str, name: i64) -> Result<Vec<i64>> {
        let mut names = Vec::new();
        for row in self.db.rows(sql, args![from_userhash(name), self.profile.as_str()]).await? {
            names.push(to_userhash(row.try_get(0)?));
        }
        Ok(names)
    }
    async fn account(&self, name: i64) -> Result<Option<(i64, bool)>> {
        let row = self.db.row("SELECT CAST(id AS SIGNED), CAST(members AS SIGNED) FROM account WHERE username = ?", args![from_userhash(name)]).await?;
        row.map(|r| Ok((r.try_get(0)?, r.try_get::<i64, _>(1)? != 0))).transpose()
    }
    async fn count(&self, table: &str, account: i64) -> Result<i64> {
        let row = self.db.row(&format!("SELECT COUNT(*) FROM {table} WHERE account_id = ? AND profile = ?"), args![account, self.profile.as_str()]).await?;
        Ok(row.ok_or("nothing was counted")?.try_get(0)?)
    }

    async fn login(&self, all: &mut Everybody, world: i64, peer: &Peer, message: &Value) -> Result {
        let name = message.name("username37")?;
        let friends = "SELECT a.username FROM account a JOIN friendlist f ON a.id = f.friend_account_id JOIN account local ON local.id = f.account_id \
            WHERE local.username = ? AND f.profile = ? ORDER BY f.created";
        let ignores = "SELECT i.value FROM account local JOIN ignorelist i ON local.id = i.account_id WHERE local.username = ? AND i.profile = ? ORDER BY i.created";
        all.serial += 1;
        let online = Online {
            world,
            private: private(&message["privateChat"]),
            staff: message["staffLvl"].as_i64().unwrap_or(0) > 1,
            friends: self.names(friends, name).await?,
            ignores: self.names(ignores, name).await?,
            since: all.serial,
        };
        let ignored: Vec<_> = online.ignores.iter().map(i64::to_string).collect();
        all.players.insert(name, online);
        all.tell_all_friends(name);
        peer.send(json!({"type": to_world::IGNORES, "username37": name.to_string(), "ignored": ignored}));
        all.tell_followers(name);
        Ok(())
    }

    async fn add_friend(&self, all: &mut Everybody, name: i64, other: i64) -> Result {
        let (Some((id, members)), Some((other_id, _))) = (self.account(name).await?, self.account(other).await?) else { return Ok(()) };
        if self.count("friendlist", id).await? < if members { 200 } else { 100 } {
            self.db.run("INSERT INTO friendlist (account_id, profile, friend_account_id) VALUES (?, ?, ?)", args![id, self.profile.as_str(), other_id]).await?;
            all.players.entry(name).and_modify(|p| p.friends.push(other));
        }
        Ok(())
    }
    async fn add_ignore(&self, all: &mut Everybody, name: i64, other: i64) -> Result {
        let Some((id, _)) = self.account(name).await? else { return Ok(()) };
        if self.count("ignorelist", id).await? < MAX_IGNORES {
            self.db.run("INSERT INTO ignorelist (account_id, profile, value) VALUES (?, ?, ?)", args![id, self.profile.as_str(), from_userhash(other)]).await?;
            all.players.entry(name).and_modify(|p| p.ignores.push(other));
        }
        Ok(())
    }

    /// Changes one of the lists of somebody.
    async fn change(&self, all: &mut Everybody, kind: i64, message: &Value) -> Result {
        let (name, other) = (message.name("username37")?, message.name("targetUsername37")?);
        // A world may know somebody who logged in while this server was away.
        let p = all.players.get(&name);
        let profile = self.profile.as_str();
        match kind {
            to_server::ADD_FRIEND => {
                if p.is_none_or(|p| !p.friends.contains(&other)) {
                    self.add_friend(all, name, other).await?;
                }
                all.tell_where(name, &[other]);
            }
            to_server::REMOVE_FRIEND => {
                let sql = "DELETE FROM friendlist WHERE profile = ? AND account_id IN (SELECT id FROM account WHERE username = ?) \
                    AND friend_account_id IN (SELECT id FROM account WHERE username = ?)";
                self.db.run(sql, args![profile, from_userhash(name), from_userhash(other)]).await?;
                all.players.entry(name).and_modify(|p| p.friends.retain(|&f| f != other));
            }
            to_server::ADD_IGNORE => {
                if p.is_none_or(|p| !p.ignores.contains(&other)) {
                    self.add_ignore(all, name, other).await?;
                }
            }
            _ => {
                let sql = "DELETE FROM ignorelist WHERE profile = ? AND value = ? AND account_id IN (SELECT id FROM account WHERE username = ?)";
                self.db.run(sql, args![profile, from_userhash(other), from_userhash(name)]).await?;
                all.players.entry(name).and_modify(|p| p.ignores.retain(|&f| f != other));
            }
        }
        // Who can see them may have changed.
        all.tell_followers(name);
        Ok(())
    }

    async fn whisper(&self, all: &Everybody, message: &Value) -> Result {
        let (name, other, chat) = (message.name("username37")?, message.name("targetUsername37")?, message.text("chat")?);
        let unknown = |name: i64| format!("there is no account {}", from_userhash(name));
        let (from, _) = self.account(name).await?.ok_or_else(|| unknown(name))?;
        let (to, _) = self.account(other).await?.ok_or_else(|| unknown(other))?;
        let sql = "INSERT INTO private_chat (account_id, profile, to_account_id, timestamp, coord, message) VALUES (?, ?, ?, ?, ?, ?)";
        self.db.run(sql, args![from, message.text("profile")?, to, date::to_db(now()), message.int("coord")?, chat]).await?;
        all.tell(other, json!({
            "type": to_world::PRIVATE_CHAT,
            "username37": name.to_string(),
            "targetUsername37": other.to_string(),
            "staffLvl": message["staffLvl"],
            "pmId": message["pmId"],
            "chat": chat,
        }));
        Ok(())
    }
}

/// What a world is told when staff asks something of it: the kind, and what else the message has under which name.
fn relayed(kind: i64) -> Option<(i64, &'static [(&'static str, &'static str)])> {
    Some(match kind {
        to_server::MUTE => (to_world::MUTE, &[("username", "username"), ("muted_until", "muted_until")]),
        to_server::KICK => (to_world::KICK, &[("username", "username")]),
        to_server::SHUTDOWN => (to_world::SHUTDOWN, &[("duration", "duration")]),
        to_server::BROADCAST => (to_world::BROADCAST, &[("broadcast", "message")]),
        to_server::TRACK => (to_world::TRACK, &[("username", "username"), ("state", "state")]),
        to_server::RELOAD => (to_world::RELOAD, &[]),
        to_server::CLEAR_LOGINS => (to_world::CLEAR_LOGINS, &[]),
        to_server::CLEAR_LOGOUTS => (to_world::CLEAR_LOGOUTS, &[]),
        to_server::QUEUE_SCRIPT => (to_world::QUEUE_SCRIPT, &[("scriptName", "scriptName"), ("username", "username")]),
        _ => return None,
    })
}

impl Service for Friend {
    const NAME: &str = "friend";
    /// The world at the other end, once it said which.
    type State = Option<i64>;

    async fn handle(self: &Arc<Self>, state: &mut Option<i64>, peer: &Peer, message: &Value) -> Result {
        let kind = message.int("type")?;
        let mut all = self.all.lock().await;
        let all = &mut *all;
        if let Some((kind, fields)) = relayed(kind) {
            if let Some(world) = all.worlds.get(&message.int("nodeId")?) {
                let mut order = json!({"type": kind});
                fields.iter().for_each(|&(from, to)| order[to] = message[from].clone());
                world.send(order);
            }
            return Ok(());
        }
        if kind == to_server::PUBLIC_CHAT {
            let sql = "INSERT INTO public_chat (session_uuid, timestamp, coord, message) VALUES (?, ?, ?, ?)";
            self.db.run(sql, args![message.text("session_uuid")?, date::to_db(message.int("nodeTime")?), message.int("coord")?, message.text("chat")?]).await?;
            return Ok(());
        }

        let first = state.is_none();
        let world = match *state {
            Some(world) => world,
            None => message.int("world")?,
        };
        if first {
            if kind == to_server::CONNECT && message["profile"] != self.profile.as_str() {
                peer.close();
                return Err(format!("world {world} is of another profile, {}", message["profile"]).into());
            }
            *state = Some(world);
            if let Some(old) = all.worlds.insert(world, peer.clone())
                && !old.is(peer)
            {
                old.close();
            }
        }
        match kind {
            to_server::CONNECT if first => {
                // It starts anew, so nobody can be there.
                let gone: Vec<_> = all.players.extract_if(|_, p| p.world == world).map(|p| p.0).collect();
                gone.into_iter().for_each(|name| all.tell_followers(name));
            }
            to_server::CONNECT => {}
            to_server::LOGIN => self.login(all, world, peer, message).await?,
            to_server::LOGOUT => {
                let name = message.name("username37")?;
                // They may be on another world already.
                if all.players.get(&name).is_some_and(|p| p.world == world) {
                    all.players.remove(&name);
                    all.tell_followers(name);
                }
            }
            to_server::CHAT_MODE => {
                let name = message.name("username37")?;
                if let Some(p) = all.players.get_mut(&name) {
                    p.private = private(&message["privateChat"]);
                    all.tell_followers(name);
                }
            }
            to_server::ADD_FRIEND..=to_server::REMOVE_IGNORE => self.change(all, kind, message).await?,
            to_server::PRIVATE_CHAT => self.whisper(all, message).await?,
            _ => return Err("nobody knows that".into()),
        }
        Ok(())
    }
}
