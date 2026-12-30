//! What the world wants from those who keep accounts, friends and logs. It never waits for them.

use crate::{player::{Kind, Queued}, socket::to_client as out, walker::PlayerId, world::World};
use lc_io::text;
use std::sync::Arc;

/// Kinds of entries in the session log.
pub const ENGINE: i32 = 0;
pub const MODERATOR: i32 = 2;
/// Players can see these.
pub const ADVENTURE: i32 = 3;

/// Ways in which riches change hands.
pub mod deal {
    pub const TRADE: i32 = 0;
    pub const PVP: i32 = 1;
    pub const STAKE: i32 = 2;
    pub const DEATH: i32 = 3;
    pub const DROP: i32 = 4;
    pub const PICKUP: i32 = 5;
    pub const PARTY_ROOM: i32 = 10;
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Goods {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i32>,
    pub name: String,
    pub count: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Wealth {
    pub session: String,
    pub coord: i32,
    pub kind: i32,
    pub items: Vec<Goods>,
    pub value: i64,
    pub recipient: Option<String>,
    pub recipient_items: Option<Vec<Goods>>,
    pub recipient_value: Option<i64>,
}

#[derive(Clone, Debug)]
pub enum Order {
    // Accounts
    Autosave { name: String, save: Arc<[u8]> },
    /// Saves somebody who left, and says so with [`World::left`].
    Logout { name: String, save: Arc<[u8]> },
    /// Puts a save aside that nobody confirmed, as the world ends.
    Rescue { name: String, save: Arc<[u8]> },
    /// Forgets that somebody was logged in who never got to play.
    ForceLogout { name: String },
    Ban { staff: String, name: String, until: i64 },
    Mute { staff: String, name: String, until: i64 },
    // Friends
    FriendLogin { name: String, private: i32, staff: i32 },
    FriendLogout { name: String },
    FriendAdd { name: String, other: i64 },
    FriendRemove { name: String, other: i64 },
    IgnoreAdd { name: String, other: i64 },
    IgnoreRemove { name: String, other: i64 },
    ChatMode { name: String, private: i32 },
    PrivateChat { name: String, staff: i32, id: i32, other: i64, text: String, coord: i32 },
    PublicChat { session: String, coord: i32, text: String },
    /// Reads the content again, after it was built anew.
    Reload { clear_shops: bool },
    // Logs
    Session { session: String, coord: i32, kind: i32, text: String },
    Wealth(Wealth),
    Report { session: String, coord: i32, offender: String, reason: i32 },
    InputTrack { session: String, data: Vec<u8> },
}

/// What staff can ask of a world from outside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Relay {
    Mute { name: String, until: Option<i64> },
    Kick { name: String },
    Broadcast { text: String },
    Shutdown { ticks: i32 },
    Track { name: String, on: bool },
    Reload,
    ClearLogins,
    ClearLogouts,
    QueueScript { script: String, name: String },
}

impl World {
    pub fn log(&mut self, id: PlayerId, kind: i32, text: String) {
        let p = &self.players[id];
        self.orders.push(Order::Session { session: p.session.clone(), coord: p.at.pack(), kind, text });
    }

    /// Notes that riches changed hands. What comes from the same event is kept together.
    pub fn log_wealth(&mut self, id: PlayerId, event: Wealth) {
        let p = &self.players[id];
        let event = Wealth { session: p.session.clone(), coord: p.at.pack(), ..event };
        if matches!(event.kind, deal::DROP | deal::PICKUP) && event.value.abs() < self.config.min_wealth as i64 {
            return;
        }
        let grouped = matches!(event.kind, deal::DEATH | deal::PVP | deal::PARTY_ROOM);
        let same = |w: &&mut Wealth| (w.kind, &w.session, &w.recipient, w.coord) == (event.kind, &event.session, &event.recipient, event.coord);
        match self.wealth.iter_mut().find(same).filter(|_| grouped) {
            Some(old) => {
                old.items.extend(event.items);
                old.value += event.value;
            }
            None => self.wealth.push(event),
        }
    }

    /// Sends somebody away at once.
    pub fn kick(&mut self, name: &str) -> bool {
        let Some(id) = self.player_named(name) else { return false };
        let p = &mut self.players[id];
        p.logging_out = true;
        p.disconnect();
        true
    }
    pub fn ban(&mut self, staff: &str, name: &str, until: i64) {
        self.kick(name);
        self.orders.push(Order::Ban { staff: staff.into(), name: name.into(), until });
    }
    pub fn mute(&mut self, staff: &str, name: &str, until: i64) {
        if let Some(id) = self.player_named(name) {
            self.players[id].muted_until = Some(until);
        }
        self.orders.push(Order::Mute { staff: staff.into(), name: name.into(), until });
    }

    pub fn relayed(&mut self, relay: Relay) {
        match relay {
            Relay::Mute { name, until } => {
                if let Some(id) = self.player_named(&name) {
                    self.players[id].muted_until = until;
                }
            }
            Relay::Kick { name } => drop(self.kick(&name)),
            Relay::Broadcast { text } => self.broadcast(&text),
            Relay::Shutdown { ticks } => self.shut_down_in(ticks),
            Relay::Track { name, on } => {
                if let Some(id) = self.player_named(&name) {
                    self.players[id].tracking.active = on;
                }
            }
            Relay::Reload => self.orders.push(Order::Reload { clear_shops: false }),
            Relay::ClearLogouts => self.forget_leaving(),
            // Whoever answers logins has to do that.
            Relay::ClearLogins => {}
            Relay::QueueScript { script, name } => {
                let script = self.scripts.by_name(&format!("[queue,{script}]")).cloned();
                if let (Some(id), Some(script)) = (self.player_named(&name), script) {
                    self.players[id].queue.push(Queued { kind: Kind::Normal, script, args: Vec::new(), delay: 0 });
                }
            }
        }
    }

    // What the friend server tells

    /// On which world friends are, or 0.
    pub fn friends_are(&mut self, who: i64, friends: &[(i32, i64)]) {
        let Some(id) = self.player_named(&text::from_userhash(who)) else { return };
        let p = &mut self.players[id];
        for &(world, friend) in friends {
            p.send(out::UPDATE_FRIENDLIST, |w| {
                w.p8(friend);
                w.p1(world);
            });
        }
        p.send(out::FRIENDLIST_LOADED, |w| w.p1(2));
    }
    pub fn ignores_are(&mut self, who: i64, ignored: &[i64]) {
        let Some(id) = self.player_named(&text::from_userhash(who)) else { return };
        self.players[id].send(out::UPDATE_IGNORELIST, |w| ignored.iter().for_each(|&i| w.p8(i)));
    }
    pub fn whispered(&mut self, from: i64, staff: i32, id: i32, to: i64, said: &str) {
        let Some(player) = self.player_named(&text::from_userhash(to)) else { return };
        let packed = text::pack_chat(&self.words.filter(said), 80);
        self.players[player].send(out::MESSAGE_PRIVATE, |w| {
            w.p8(from);
            w.p4(id);
            w.p1(staff.min(3));
            w.data.extend(packed);
        });
    }
}
