//! The login server: accounts, saves and hiscores.

use crate::{
    Result, args, date,
    db::Db,
    files::Saves,
    service::{self, Fields, Peer, Service},
};
use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use lc_io::text;
use lc_server::{config::Config, now, save::Character, stats};
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, PoisonError},
    thread::available_parallelism,
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};

/// What the login server answers to somebody who wants to play.
pub mod answer {
    pub const OK: i64 = 0;
    pub const WRONG_PASSWORD: i64 = 1;
    pub const BACK: i64 = 2;
    pub const ALREADY_IN: i64 = 3;
    pub const NEW: i64 = 4;
    pub const BANNED: i64 = 5;
    pub const REFUSED: i64 = 7;
    pub const BUSY: i64 = 8;
    pub const NOT_A_MEMBER: i64 = 9;
    pub const HOPPING: i64 = 10;
}

pub struct Login {
    config: Arc<Config>,
    db: Arc<Db>,
    saves: Saves,
    /// Who is being let in right now.
    busy: Mutex<HashSet<String>>,
    /// Checking a password keeps a processor busy for a while, so only as many are checked at once as there are.
    checks: Semaphore,
    /// How much work it is to check a password.
    cost: u32,
}

/// Whoever has waited this long for their password to be checked has likely given up.
const QUEUE: Duration = Duration::from_secs(8);

#[derive(Debug)]
struct Account {
    id: i64,
    password: String,
    banned_until: Option<String>,
    muted_until: Option<String>,
    staff: i64,
    members: bool,
    /// There is none until the account first played in this profile.
    logins: Option<Logins>,
}

#[derive(Debug)]
struct Logins {
    /// The world that the account plays on, or 0.
    on: i64,
    last_on: i64,
    left: Option<String>,
}

fn future(date: &Option<String>) -> bool {
    date.as_deref().and_then(date::parse).is_some_and(|until| until > now())
}

/// Names and profiles become names of files and folders.
fn plain(name: &str) -> Result<&str> {
    let good = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if good { Ok(name) } else { Err(format!("{name:?} is no name").into()) }
}

/// Takes a name off the list of those who are busy, however that ends.
struct Busy<'a>(&'a Login, String);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.1);
    }
}

impl Login {
    pub fn new(config: Arc<Config>, db: Arc<Db>, saves: Saves, cost: u32) -> Arc<Self> {
        let checks = Semaphore::new(available_parallelism().map_or(2, |n| n.get()));
        Arc::new(Login { config, db, saves, busy: Mutex::default(), checks, cost })
    }

    async fn account(&self, name: &str, profile: &str) -> Result<Option<Account>> {
        const SQL: &str = "SELECT CAST(id AS SIGNED), password, CAST(banned_until AS CHAR), CAST(muted_until AS CHAR), CAST(staffmodlevel AS SIGNED), \
            CAST(members AS SIGNED), CAST(account_id AS SIGNED), CAST(logged_in AS SIGNED), CAST(logged_out AS SIGNED), CAST(logout_time AS CHAR) \
            FROM account LEFT JOIN account_login ON account_id = id AND profile = ? WHERE username = ?";
        let Some(row) = self.db.row(SQL, args![profile, name]).await? else { return Ok(None) };
        Ok(Some(Account {
            id: row.try_get(0)?,
            password: row.try_get(1)?,
            banned_until: row.try_get(2)?,
            muted_until: row.try_get(3)?,
            staff: row.try_get(4)?,
            members: row.try_get::<i64, _>(5)? != 0,
            logins: match row.try_get::<Option<i64>, _>(6)? {
                Some(_) => Some(Logins { on: row.try_get(7)?, last_on: row.try_get(8)?, left: row.try_get(9)? }),
                None => None,
            },
        }))
    }

    async fn check_in(self: &Arc<Self>, message: &Value) -> Result<Value> {
        let refuse = |answer: i64| Ok(json!({"response": answer}));
        let name = text::from_userhash(text::to_userhash(message.text("username")?));
        let (name, profile, node) = (plain(&name)?, plain(message.text("profile")?)?, message.int("nodeId")?);
        if !self.busy.lock().unwrap_or_else(PoisonError::into_inner).insert(name.into()) {
            return refuse(answer::BUSY);
        }
        let _busy = Busy(self, name.into());

        let address = message.text("remoteAddress")?;
        if self.db.row("SELECT ip FROM ipban WHERE ip = ?", args![address]).await?.is_some() {
            return refuse(answer::REFUSED);
        }
        // Case never mattered in passwords.
        let password = message.text("password")?.to_lowercase();
        let mut account = self.account(name, profile).await?;
        if account.is_none() && !self.config.registration {
            let Ok(turn) = timeout(QUEUE, self.checks.acquire()).await else { return refuse(answer::BUSY) };
            let (password, cost) = (password.clone(), self.cost);
            let hash = tokio::task::spawn_blocking(move || bcrypt::hash(password, cost)).await??;
            drop(turn);
            let sql = "INSERT INTO account (username, password, registration_ip, registration_date) VALUES (?, ?, ?, ?)";
            self.db.run(sql, args![name, hash, address, date::to_db(now())]).await?;
            account = self.account(name, profile).await?;
        } else if let Some(account) = &account {
            let Ok(turn) = timeout(QUEUE, self.checks.acquire()).await else { return refuse(answer::BUSY) };
            let hash = account.password.clone();
            if !tokio::task::spawn_blocking(move || bcrypt::verify(password, &hash)).await?.unwrap_or(false) {
                return refuse(answer::WRONG_PASSWORD);
            }
            drop(turn);
        }
        let Some(mut account) = account else { return refuse(answer::WRONG_PASSWORD) };
        if future(&account.banned_until) {
            return refuse(answer::BANNED);
        }
        if message["nodeMembers"] == true && !account.members {
            if !self.config.auto_members {
                return refuse(answer::NOT_A_MEMBER);
            }
            self.db.run("UPDATE account SET members = 1 WHERE id = ?", args![account.id]).await?;
            account.members = true;
        }

        let on = account.logins.as_ref().map_or(0, |l| l.on);
        let back = message["reconnecting"] == true && on == node && on != 0;
        if !back && on != 0 {
            return refuse(answer::ALREADY_IN);
        }
        let left = account.logins.as_ref().and_then(|l| Some((l.last_on, date::parse(l.left.as_deref()?)?)));
        if !back && account.staff < 2 && let Some((last_on, left)) = left && last_on != 0 && last_on != node {
            let remaining = left - (now() - i64::from(self.config.hop_time));
            if remaining > 0 {
                return Ok(json!({"response": answer::HOPPING, "remaining": remaining}));
            }
        }
        let sql = "INSERT INTO session (uuid, account_id, profile, world, timestamp, uid, ip) VALUES (?, ?, ?, ?, ?, ?, ?)";
        self.db.run(sql, args![message.text("socket")?, account.id, profile, node, date::to_db(message.int("nodeTime")?), message.int("uid")?, address]).await?;

        let mut reply = json!({
            "account_id": account.id,
            "staffmodlevel": account.staff,
            "muted_until": account.muted_until.as_deref().and_then(date::parse).map(date::to_iso),
            "members": account.members,
            "messageCount": 0,
        });
        reply["response"] = if back { answer::BACK } else { answer::OK }.into();
        if !back || message["hasSave"] != true {
            match self.saves.read(profile, name).await? {
                Some(save) if Character::verify(&save) => reply["save"] = BASE64.encode(save).into(),
                // Starting over would lose what they had, so somebody has to look at it first.
                Some(_) => {
                    service::complain(Self::NAME, &format!("the save of {name} is damaged"));
                    return refuse(answer::REFUSED);
                }
                None if back || account.logins.as_ref().is_some_and(|l| l.left.is_some()) => {
                    service::complain(Self::NAME, &format!("the save of {name} is gone"));
                    return refuse(answer::REFUSED);
                }
                None => reply["response"] = answer::NEW.into(),
            }
        }
        if !back {
            let since = date::to_db(now());
            if account.logins.is_some() {
                self.db.run("UPDATE account_login SET logged_in = ?, login_time = ? WHERE account_id = ? AND profile = ?", args![node, since, account.id, profile]).await?;
            } else {
                self.db.run("INSERT INTO account_login (logged_in, login_time, account_id, profile) VALUES (?, ?, ?, ?)", args![node, since, account.id, profile]).await?;
            }
        }
        Ok(reply)
    }

    async fn check_out(&self, message: &Value) -> Result {
        let (name, profile) = (plain(message.text("username")?)?, plain(message.text("profile")?)?);
        let save = BASE64.decode(message.text("save")?)?;
        let saved = self.saves.write_checked(profile, name, &save).await?;
        let Some(account) = self.account(name, profile).await? else { return Ok(()) };
        let sql = "UPDATE account_login SET logged_in = 0, login_time = NULL, logged_out = ?, logout_time = ? WHERE account_id = ? AND profile = ?";
        self.db.run(sql, args![message.int("nodeId")?, date::to_db(now()), account.id, profile]).await?;
        if saved && account.staff <= 1 && !future(&account.banned_until) {
            // The save is what counts. This can be done again next time.
            if let Err(e) = self.rank(account.id, profile, &save).await {
                service::complain(Self::NAME, &format!("could not update the hiscores of {name}: {e}"));
            }
        }
        Ok(())
    }

    async fn rank(&self, account: i64, profile: &str, save: &[u8]) -> Result {
        let (_, xp) = Character::progress(save);
        let skills = || (0..stats::COUNT).filter(|&s| stats::exists(s)).map(|s| (s as i64 + 1, i64::from(stats::level_of(xp[s])), i64::from(xp[s])));
        let total = skills().fold((0, 0, 0), |sum, s| (0, sum.1 + s.1, sum.2 + s.2));
        self.rank_in("hiscore_large", account, profile, &[total]).await?;
        self.rank_in("hiscore", account, profile, &skills().filter(|s| s.1 >= 15).collect::<Vec<_>>()).await
    }
    /// `ranks` are kinds, levels and experience.
    async fn rank_in(&self, table: &str, account: i64, profile: &str, ranks: &[(i64, i64, i64)]) -> Result {
        let sql = format!("SELECT CAST(type AS SIGNED), CAST(value AS SIGNED) FROM {table} WHERE account_id = ? AND profile = ?");
        let mut known = Vec::new();
        for row in self.db.rows(&sql, args![account, profile]).await? {
            known.push((row.try_get::<i64, _>(0)?, row.try_get::<i64, _>(1)?));
        }
        for &(kind, level, value) in ranks {
            let sql = match known.iter().find(|k| k.0 == kind) {
                Some(k) if k.1 == value => continue,
                Some(_) => format!("UPDATE {table} SET level = ?, value = ?, date = ? WHERE account_id = ? AND profile = ? AND type = ?"),
                None => format!("INSERT INTO {table} (level, value, date, account_id, profile, type) VALUES (?, ?, ?, ?, ?, ?)"),
            };
            self.db.run(&sql, args![level, value, date::to_db(now()), account, profile, kind]).await?;
        }
        Ok(())
    }

    /// Keeps a ban or a mute.
    async fn punish(&self, column: &str, message: &Value) -> Result {
        let until = &message["until"];
        let until = until.as_i64().or_else(|| date::parse(until.as_str()?)).ok_or("until is missing")?;
        let sql = format!("UPDATE account SET {column} = ? WHERE username = ?");
        self.db.run(&sql, args![date::to_db(until), message.text("username")?]).await?;
        Ok(())
    }
}

impl Service for Login {
    const NAME: &str = "login";
    type State = ();

    async fn handle(self: &Arc<Self>, _: &mut (), peer: &Peer, message: &Value) -> Result {
        match message.text("type")? {
            "world_startup" => {
                let sql = "UPDATE account_login SET logged_in = 0, login_time = NULL WHERE logged_in = ? AND profile = ?";
                self.db.run(sql, args![message.int("nodeId")?, message.text("profile")?]).await?;
            }
            "player_login" => {
                // Checking a password takes long, and nobody else should wait for that.
                let (login, peer, message) = (self.clone(), peer.clone(), message.clone());
                tokio::spawn(async move {
                    match login.check_in(&message).await {
                        Ok(mut reply) => {
                            reply["replyTo"] = message["replyTo"].clone();
                            peer.send(reply);
                        }
                        Err(e) => {
                            service::complain(Self::NAME, &format!("could not let {} in: {e}", message["username"]));
                            peer.send(json!({"replyTo": message["replyTo"], "response": -1}));
                        }
                    }
                });
            }
            "player_logout" => {
                self.check_out(message).await?;
                peer.send(json!({"replyTo": message["replyTo"], "response": 0}));
            }
            "player_autosave" => {
                let save = BASE64.decode(message.text("save")?)?;
                self.saves.write_checked(plain(message.text("profile")?)?, plain(message.text("username")?)?, &save).await?;
            }
            "player_force_logout" => {
                let sql = "UPDATE account_login SET logged_in = 0, login_time = NULL WHERE profile = ? AND account_id IN (SELECT id FROM account WHERE username = ?)";
                self.db.run(sql, args![message.text("profile")?, message.text("username")?]).await?;
            }
            "player_ban" => self.punish("banned_until", message).await?,
            "player_mute" => self.punish("muted_until", message).await?,
            other => return Err(format!("nobody knows {other}").into()),
        }
        Ok(())
    }
}
