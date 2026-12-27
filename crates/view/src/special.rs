//! Components whose contents the client makes up itself, by client code.

use crate::Local;
use lc_cache::interface::Component;
use lc_client::Game;
use lc_io::text;
use std::borrow::Cow;

pub(crate) const REPORT_INPUT: u16 = 600;
pub(crate) const REPORT_RULES: std::ops::RangeInclusive<u16> = 601..=612;
pub(crate) const MOD_MUTE: u16 = 613;
pub(crate) const DESIGN_PREVIEW: u16 = 327;
pub(crate) const SWITCH_TO_MALE: u16 = 324;
pub(crate) const SWITCH_TO_FEMALE: u16 = 325;
const FRIENDS_SIZE: u16 = 203;
const IGNORES_SIZE: u16 = 503;

/// A line of the friend or ignore list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    Friend(usize),
    FriendWorld(usize),
    Ignore(usize),
}

pub(crate) fn entry(clientcode: u16) -> Option<Entry> {
    let code = clientcode as usize;
    Some(match code {
        1..=100 => Entry::Friend(code - 1),
        101..=200 => Entry::FriendWorld(code - 101),
        401..=500 => Entry::Ignore(code - 401),
        701..=800 => Entry::Friend(code - 601),
        801..=900 => Entry::FriendWorld(code - 701),
        _ => return None,
    })
}

impl Entry {
    /// Whether the list is long enough for this line, which makes it a button.
    pub fn exists(self, game: &Game) -> bool {
        match self {
            Entry::Friend(i) | Entry::FriendWorld(i) => game.friend_status == 2 && i < game.friends.len(),
            Entry::Ignore(i) => game.friend_status != 0 && i < game.ignores.len(),
        }
    }
}

fn days_ago(days: u32) -> Cow<'static, str> {
    match days {
        0 => "earlier today".into(),
        1 => "yesterday".into(),
        _ => format!("{days} days ago").into(),
    }
}

/// Text, and a colour if that changes too, of a component that the client fills in.
pub(crate) fn text<'a>(game: &'a Game, local: &'a Local, cycle: i64, clientcode: u16) -> Option<(Cow<'a, str>, Option<u32>)> {
    let status = game.friend_status;
    if let Some(entry) = entry(clientcode) {
        let text = match entry {
            _ if entry.exists(game) => match entry {
                Entry::Friend(i) => game.friends[i].name.as_str().into(),
                Entry::FriendWorld(i) => match game.friends[i].world {
                    0 => "@red@Offline".into(),
                    w => format!("{}World-{}", if w == local.world { "@gre@" } else { "@yel@" }, w as i32 - 9).into(),
                },
                Entry::Ignore(i) => text::screen_name_of(game.ignores[i]).into(),
            },
            Entry::Friend(0) if status == 0 => "Loading friend list".into(),
            Entry::Friend(0) if status == 1 => "Connecting to friendserver".into(),
            Entry::Friend(1) if status != 2 => "Please wait...".into(),
            Entry::Ignore(0) if status == 0 => "Loading ignore list".into(),
            Entry::Ignore(1) if status == 0 => "Please wait...".into(),
            _ => "".into(),
        };
        return Some((text, None));
    }
    let welcome = game.welcome;
    let recovery = welcome.map_or(201, |w| w.days_since_recovery_change);
    let members = welcome.is_some_and(|w| w.members_elsewhere);
    // Three lines: advice for members, a missing recovery question, or a recent change of one.
    let line = |advice: &'static str, unset: &'static str, changed: Cow<'static, str>| match recovery {
        201 if members => advice.into(),
        201 => "".into(),
        200 => unset.into(),
        _ => changed,
    };
    Some(match clientcode {
        REPORT_INPUT => (format!("{}{}", local.report_name, if cycle % 20 < 10 { '|' } else { ' ' }).into(), None),
        MOD_MUTE if game.staff_level < 1 => ("".into(), None),
        MOD_MUTE if local.report_mute => ("Moderator option: Mute player for 48 hours: <ON>".into(), Some(0xff0000)),
        MOD_MUTE => ("Moderator option: Mute player for 48 hours: <OFF>".into(), Some(0xffffff)),
        650 | 655 => match welcome {
            Some(w) if w.last_address != 0 => {
                let mut text = format!("You last logged in {}", days_ago(w.days_since_login as u32));
                let ip = w.last_address.to_be_bytes();
                // Servers send a loopback address instead of the real one for privacy.
                if ip[0] != 127 {
                    text += &format!(" from: {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
                }
                (text.into(), None)
            }
            _ => ("".into(), None),
        },
        651 => match welcome.map_or(0, |w| w.unread_messages) {
            0 => ("0 unread messages".into(), Some(0xffff00)),
            1 => ("1 unread message".into(), Some(0x00ff00)),
            n => (format!("{n} unread messages").into(), Some(0x00ff00)),
        },
        652 => {
            let mut when = days_ago(recovery as u32).into_owned();
            when[..1].make_ascii_uppercase();
            let changed = format!("{when} you changed your recovery questions").into();
            (line("@yel@This is a non-members world: @whi@Since you are a member we", "You have not yet set any password recovery questions.", changed), None)
        }
        653 => {
            let changed = "If you do not remember making this change then cancel it immediately".into();
            let unset = "We strongly recommend you do so now to secure your account.";
            (line("@whi@recommend you use a members world instead. You may use", unset, changed), None)
        }
        654 => {
            let page = "Do this from the 'account management' area on our front webpage";
            (line("@whi@this world but member benefits are unavailable whilst here.", page, page.into()), None)
        }
        _ => return None,
    })
}

/// Height of what a layer scrolls over. The friend and ignore lists grow.
pub(crate) fn scroll_height(game: &Game, component: &Component, stored: i32) -> i32 {
    let lines = match component.clientcode {
        FRIENDS_SIZE if game.friend_status == 2 => game.friends.len(),
        FRIENDS_SIZE => 0,
        IGNORES_SIZE => game.ignores.len(),
        _ => return stored,
    };
    (lines as i32 * 15 + 20).max(component.height + 1)
}
