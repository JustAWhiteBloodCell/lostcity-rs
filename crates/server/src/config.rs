//! `data/config/world.json`, with the same settings and defaults as the original server.

use crate::types::Error;
use serde_json::{Map, Value};
use std::{collections::HashMap, path::Path};

macro_rules! settings {
    ($($(#[$doc:meta])* $field:ident: $type:ty = $default:expr, $($key:literal).+, $env:literal;)*) => {
        #[derive(Clone, Debug, PartialEq)]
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
            /// The settings in the order and form of the original's file.
            pub fn to_json(&self) -> Value {
                let mut json = Value::Object(Map::new());
                $(json$([$key])+ = self.$field.clone().into();)*
                json
            }
            /// Settings as they were kept before there was a `world.json`.
            fn apply_env(&mut self, env: &HashMap<String, String>) {
                $(if let Some(v) = env.get($env).and_then(|v| <$type as Setting>::read(&Value::from(v.as_str()))) {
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
fn whole(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}
impl Setting for i32 {
    fn read(v: &Value) -> Option<Self> {
        whole(v)?.try_into().ok()
    }
}
impl Setting for u16 {
    fn read(v: &Value) -> Option<Self> {
        whole(v)?.try_into().ok()
    }
}
impl Setting for String {
    fn read(v: &Value) -> Option<Self> {
        v.as_str().map(str::to_owned)
    }
}

settings! {
    /// The login, friend and logger servers run along with the world.
    easy: bool = false, "easyStartup", "EASY_STARTUP";
    /// Accounts are made on a website, so logging in with a new name does not make one.
    registration: bool = true, "website"."registration", "WEBSITE_REGISTRATION";
    web_port: u16 = if cfg!(any(windows, target_os = "macos")) { 80 } else { 8888 }, "web"."port", "WEB_PORT";
    /// Browsers may only play from this site, if there is one.
    allowed_origin: String = String::new(), "web"."allowedOrigin", "WEB_ALLOWED_ORIGIN";
    /// Who may say for whom they connect: `true` for anybody, or addresses.
    trust_proxy: String = String::new(), "web"."trustProxy", "WEB_TRUST_PROXY";
    management_port: u16 = 8898, "web"."managementPort", "WEB_MANAGEMENT_PORT";
    revision: i32 = 289, "engine"."revision", "ENGINE_REVISION";
    node: i32 = 10, "node"."id", "NODE_ID";
    port: u16 = 43594, "node"."port", "NODE_PORT";
    members: bool = true, "node"."members", "NODE_MEMBERS";
    /// On a members' world, everybody who logs in becomes a member.
    auto_members: bool = true, "node"."autoSubscribeMembers", "NODE_AUTO_SUBSCRIBE_MEMBERS";
    xp_rate: i32 = 1, "node"."xpRate", "NODE_XPRATE";
    production: bool = false, "node"."production", "NODE_PRODUCTION";
    min_wealth: i32 = 10, "node"."minimumWealthValueEvent", "NODE_MINIMUM_WEALTH_VALUE_EVENT";
    /// Everybody may use the test commands, and script errors are shown in chat.
    debug: bool = true, "node"."debug", "NODE_DEBUG";
    /// Says how long ticks take.
    debug_profile: bool = false, "node"."debugProfile", "NODE_DEBUG_PROFILE";
    client_routes: bool = true, "node"."clientRoutefinder", "NODE_CLIENT_ROUTEFINDER";
    profile: String = "main".into(), "node"."profile", "NODE_PROFILE";
    max_players: i32 = 1000, "node"."maxConnected", "NODE_MAX_CONNECTED";
    debug_char: String = "~".into(), "node"."debugProcChar", "NODE_DEBUGPROC_CHAR";
    hop_time: i32 = 45_000, "node"."hopTime", "NODE_HOP_TIME";
    address_limit: i32 = 30, "node"."rateLimitAddressLogin", "NODE_RATELIMIT_ADDRESS_LOGIN";
    device_limit: i32 = 5, "node"."rateLimitDeviceLogin", "NODE_RATELIMIT_DEVICE_LOGIN";
    login: bool = false, "login"."enabled", "LOGIN_SERVER";
    login_host: String = "localhost".into(), "login"."host", "LOGIN_HOST";
    login_port: u16 = 43500, "login"."port", "LOGIN_PORT";
    friend: bool = false, "friend"."enabled", "FRIEND_SERVER";
    friend_host: String = "localhost".into(), "friend"."host", "FRIEND_HOST";
    friend_port: u16 = 45099, "friend"."port", "FRIEND_PORT";
    logger: bool = false, "logger"."enabled", "LOGGER_SERVER";
    logger_host: String = "localhost".into(), "logger"."host", "LOGGER_HOST";
    logger_port: u16 = 43501, "logger"."port", "LOGGER_PORT";
    db_backend: String = "sqlite".into(), "db"."backend", "DB_BACKEND";
    db_host: String = "localhost".into(), "db"."host", "DB_HOST";
    db_port: u16 = 3306, "db"."port", "DB_PORT";
    db_user: String = "root".into(), "db"."user", "DB_USER";
    db_pass: String = "password".into(), "db"."pass", "DB_PASS";
    db_name: String = "lostcity".into(), "db"."name", "DB_NAME";
    db_verbose: bool = false, "db"."verbose", "KYSELY_VERBOSE";
    // Only the original can build the content, but these are kept for it.
    build_verbose: bool = false, "build"."verbose", "BUILD_VERBOSE";
    build_startup: bool = false, "build"."startup", "BUILD_STARTUP";
    build_verify: bool = true, "build"."verify", "BUILD_VERIFY";
    build_verify_folder: bool = true, "build"."verifyFolder", "BUILD_VERIFY_FOLDER";
    build_verify_pack: bool = true, "build"."verifyPack", "BUILD_VERIFY_PACK";
    build_live_reload: bool = true, "build"."liveReload", "BUILD_LIVE_RELOAD";
    /// Where the content is, from the folder of the engine.
    content: String = "../content".into(), "build"."srcDir", "BUILD_SRC_DIR";
}

/// What is wrong with some settings, by the setting.
pub type Problems = Vec<(String, String)>;

impl Config {
    /// Settings from JSON. Those that are missing or make no sense have their defaults.
    pub fn from_json(json: &Value) -> Self {
        let mut config = Config::default();
        config.apply(json);
        if json["db"].get("verbose").is_none() {
            config.db_verbose = bool::read(&json["db"]["kyselyVerbose"]).unwrap_or(config.db_verbose);
        }
        config
    }

    /// Reads `data/config/world.json` in the folder of the engine. Before there was such a file, the settings
    /// were in `.env`. Without either, everything has its default.
    pub fn load(engine: &Path) -> Result<Self, Error> {
        let file = engine.join("data/config/world.json");
        match std::fs::read_to_string(&file) {
            Ok(text) => return Ok(Config::from_json(&serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", file.display()).into()),
        }
        let Ok(text) = std::fs::read_to_string(engine.join(".env")) else { return Ok(Config::default()) };
        let config = Config::from_env(&text);
        config.save(engine)?;
        Ok(config)
    }

    pub fn save(&self, engine: &Path) -> Result<(), Error> {
        let mut text = Vec::new();
        let indent = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        serde::Serialize::serialize(&self.to_json(), &mut serde_json::Serializer::with_formatter(&mut text, indent))?;
        text.push(b'\n');
        let folder = engine.join("data/config");
        std::fs::create_dir_all(&folder)?;
        Ok(std::fs::write(folder.join("world.json"), text)?)
    }

    fn from_env(text: &str) -> Self {
        let mut env = HashMap::new();
        for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            let key = key.strip_prefix("export").filter(|k| k.starts_with(char::is_whitespace)).unwrap_or(key).trim();
            let bare = ['"', '\''].into_iter().find_map(|q| value.strip_prefix(q)?.strip_suffix(q));
            env.insert(key.to_owned(), bare.unwrap_or(value).to_owned());
        }
        let mut config = Config::default();
        // That is how the time to hop was called once, by mistake.
        config.hop_time = env.get("NODE_MAX_NPCS").and_then(|v| v.parse().ok()).unwrap_or(config.hop_time);
        config.apply_env(&env);
        config
    }

    /// Tells what is wrong with settings before they are kept. `engine` is where relative folders start.
    pub fn problems(json: &Value, engine: &Path) -> Problems {
        let config = Config::from_json(json);
        let mut problems = Problems::new();
        let mut wrong = |key: &str, why: String| problems.push((key.into(), why));
        // What does not fit became the default by now, so this looks at what was given.
        let given = |key: &str| {
            let (section, name) = key.split_once('.').unwrap_or((key, ""));
            match &json[section][name] {
                Value::Null => whole(&config.to_json()[section][name]),
                value => whole(value),
            }
        };
        let mut range = |key: &str, min: i64, max: i64| {
            if !given(key).is_some_and(|v| (min..=max).contains(&v)) {
                wrong(key, format!("Enter a whole number from {min} to {max}."));
            }
        };
        range("node.id", 1, 255);
        range("node.maxConnected", 1, 2046);
        range("node.xpRate", 0, i32::MAX.into());
        range("node.hopTime", 0, 86_400_000);
        range("node.minimumWealthValueEvent", 0, i32::MAX.into());
        range("node.rateLimitAddressLogin", 0, 100_000);
        range("node.rateLimitDeviceLogin", 0, 100_000);
        range("engine.revision", 1, 65535);
        if config.db_backend == "mysql" {
            range("db.port", 1, 65535);
        }
        let mut ports = vec!["web.port", "node.port", "web.managementPort"];
        let services = ["login.port", "friend.port", "logger.port"];
        services.iter().chain(&ports).for_each(|key| range(key, 1, 65535));
        if config.easy {
            ports.extend(services);
        }
        for (at, key) in ports.iter().enumerate() {
            if let Some(other) = ports[..at].iter().find(|other| given(other) == given(key)) {
                let why = format!("Port {} is used by more than one setting.", given(key).unwrap_or(0));
                wrong(key, why.clone());
                wrong(other, why);
            }
        }
        for (key, on, host) in [
            ("login.host", config.login, &config.login_host),
            ("friend.host", config.friend, &config.friend_host),
            ("logger.host", config.logger, &config.logger_host),
        ] {
            if on && host.trim().is_empty() {
                wrong(key, "Enter an address.".into());
            }
        }
        if config.profile.is_empty() || !config.profile.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            wrong("node.profile", "Use only letters, numbers, dashes and underscores.".into());
        }
        if config.debug_char.chars().count() != 1 {
            wrong("node.debugProcChar", "Enter a single character.".into());
        }
        let content = engine.join(&config.content);
        if !content.exists() {
            wrong("build.srcDir", format!("No folder was found at {}.", content.display()));
        }
        match config.db_backend.as_str() {
            "mysql" => {
                for (key, value) in [("db.host", &config.db_host), ("db.user", &config.db_user), ("db.name", &config.db_name)] {
                    if value.trim().is_empty() {
                        wrong(key, "This is required.".into());
                    }
                }
            }
            "sqlite" => {}
            _ => wrong("db.backend", "Choose sqlite or mysql.".into()),
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn there_and_back() {
        let json = json!({"node": {"id": "12", "port": 70000, "debug": "false"}, "db": {"kyselyVerbose": true}, "easyStartup": true});
        let config = Config::from_json(&json);
        assert_eq!((config.node, config.port, config.debug, config.db_verbose, config.easy), (12, 43594, false, true, true));
        assert_eq!(Config::from_json(&config.to_json()), config);
        let wrong = Config::problems(&json, Path::new("/nowhere"));
        assert_eq!(wrong.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["node.port", "build.srcDir"]);
        let same = json!({"web": {"port": 5}, "node": {"port": 5}, "build": {"srcDir": "/"}});
        assert_eq!(Config::problems(&same, Path::new("/")).len(), 2);
    }

    #[test]
    fn old_settings() {
        let config = Config::from_env("# comment\nexport NODE_ID = 3\nWEB_PORT=\"81\"\n\nNODE_MAX_NPCS=7\nLOGIN_SERVER=true\nnonsense");
        assert_eq!((config.node, config.web_port, config.hop_time, config.login), (3, 81, 7, true));
    }
}
