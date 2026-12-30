//! `data/config/world.json`, with the same settings and defaults as the original server.

use crate::types::Error;
use serde_json::Value;
use std::path::Path;

macro_rules! settings {
    ($($(#[$doc:meta])* $field:ident: $type:ty = $default:expr, $($key:literal).+;)*) => {
        #[derive(Clone, Debug)]
        pub struct Config {
            $($(#[$doc])* pub $field: $type,)*
        }
        impl Default for Config {
            fn default() -> Self {
                Config { $($field: $default,)* }
            }
        }
        impl Config {
            fn apply(&mut self, json: &Value) {
                $(if let Some(v) = <$type as Setting>::read(&json$([$key])+) {
                    self.$field = v;
                })*
            }
        }
    };
}

trait Setting: Sized {
    fn read(v: &Value) -> Option<Self>;
}
// The original accepts numbers and booleans written as text.
impl Setting for bool {
    fn read(v: &Value) -> Option<Self> {
        v.as_bool().or_else(|| v.as_str()?.parse().ok())
    }
}
impl Setting for i32 {
    fn read(v: &Value) -> Option<Self> {
        i32::try_from(v.as_i64()?).ok().or_else(|| v.as_str()?.parse().ok())
    }
}
impl Setting for u16 {
    fn read(v: &Value) -> Option<Self> {
        v.as_u64().map_or_else(|| v.as_str()?.parse().ok(), |v| u16::try_from(v).ok())
    }
}
impl Setting for String {
    fn read(v: &Value) -> Option<Self> {
        v.as_str().map(str::to_owned)
    }
}

settings! {
    /// Accounts are made on a website, so logging in with a new name does not make one.
    registration: bool = true, "website"."registration";
    web_port: u16 = 8888, "web"."port";
    revision: i32 = 289, "engine"."revision";
    node: i32 = 10, "node"."id";
    port: u16 = 43594, "node"."port";
    members: bool = true, "node"."members";
    /// On a members' world, everybody who logs in becomes a member.
    auto_members: bool = true, "node"."autoSubscribeMembers";
    xp_rate: i32 = 1, "node"."xpRate";
    production: bool = false, "node"."production";
    min_wealth: i32 = 10, "node"."minimumWealthValueEvent";
    /// Everybody may use the test commands, and script errors are shown in chat.
    debug: bool = true, "node"."debug";
    client_routes: bool = true, "node"."clientRoutefinder";
    profile: String = "main".into(), "node"."profile";
    max_players: i32 = 1000, "node"."maxConnected";
    debug_char: String = "~".into(), "node"."debugProcChar";
    hop_time: i32 = 45_000, "node"."hopTime";
    address_limit: i32 = 30, "node"."rateLimitAddressLogin";
    device_limit: i32 = 5, "node"."rateLimitDeviceLogin";
    login: bool = false, "login"."enabled";
    friend: bool = false, "friend"."enabled";
    logger: bool = false, "logger"."enabled";
    db_backend: String = "sqlite".into(), "db"."backend";
    db_host: String = "localhost".into(), "db"."host";
    db_port: u16 = 3306, "db"."port";
    db_user: String = "root".into(), "db"."user";
    db_pass: String = "password".into(), "db"."pass";
    db_name: String = "lostcity".into(), "db"."name";
}

impl Config {
    /// Reads the settings in `file`. Without that file, everything has its default.
    pub fn load(file: &Path) -> Result<Self, Error> {
        let mut config = Config::default();
        match std::fs::read_to_string(file) {
            Ok(text) => config.apply(&serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", file.display()).into()),
        }
        Ok(config)
    }
}
