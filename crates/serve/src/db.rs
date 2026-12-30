//! The database of the original server: SQLite in `db.sqlite`, or MySQL.

use crate::{Result, date};
use lc_server::config::Config;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use sha2::{Digest, Sha256};
use sqlx::{
    Any, AnyConnection, AnyPool, AssertSqlSafe, Connection, Row,
    any::{AnyArguments, AnyPoolOptions, AnyRow},
    query::Query,
};
use std::{path::Path, sync::Mutex};

pub struct Db {
    pool: AnyPool,
    mysql: bool,
    verbose: bool,
    /// Keeps a database that is only in memory.
    _anchor: Option<Mutex<AnyConnection>>,
}

#[derive(Clone, Debug)]
pub enum Arg {
    Int(i64),
    Text(String),
    Bytes(Vec<u8>),
    Null,
}

impl From<i64> for Arg {
    fn from(v: i64) -> Self {
        Arg::Int(v)
    }
}
impl From<i32> for Arg {
    fn from(v: i32) -> Self {
        Arg::Int(v.into())
    }
}
impl From<&str> for Arg {
    fn from(v: &str) -> Self {
        Arg::Text(v.into())
    }
}
impl From<String> for Arg {
    fn from(v: String) -> Self {
        Arg::Text(v)
    }
}
impl From<Vec<u8>> for Arg {
    fn from(v: Vec<u8>) -> Self {
        Arg::Bytes(v)
    }
}
impl<T: Into<Arg>> From<Option<T>> for Arg {
    fn from(v: Option<T>) -> Self {
        v.map_or(Arg::Null, Into::into)
    }
}

/// Values for the question marks in a query.
#[macro_export]
macro_rules! args {
    ($($arg:expr),* $(,)?) => { vec![$($crate::db::Arg::from($arg)),*] };
}

/// What may stand in an address as it is.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'/');

fn mysql_url(config: &Config, name: &str) -> String {
    let plain = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    // The original does not encrypt either.
    format!("mysql://{}:{}@{}:{}/{}?ssl-mode=PREFERRED&timezone=%2B00%3A00", plain(&config.db_user), plain(&config.db_pass), config.db_host, config.db_port, plain(name))
}

/// The folders of changes to the database, in their order.
fn migrations(engine: &Path, mysql: bool) -> Result<Vec<(String, String)>> {
    let folder = engine.join("prisma").join(if mysql { "multiworld" } else { "singleworld" }).join("migrations");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let entry = entry?;
        let file = entry.path().join("migration.sql");
        if file.is_file() {
            found.push((entry.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(file)?));
        }
    }
    found.sort();
    Ok(found)
}

const SQLITE_LOG: &str = r#"CREATE TABLE IF NOT EXISTS "_prisma_migrations" (
    "id"                    TEXT PRIMARY KEY NOT NULL,
    "checksum"              TEXT NOT NULL,
    "finished_at"           DATETIME,
    "migration_name"        TEXT NOT NULL,
    "logs"                  TEXT,
    "rolled_back_at"        DATETIME,
    "started_at"            DATETIME NOT NULL DEFAULT current_timestamp,
    "applied_steps_count"   INTEGER UNSIGNED NOT NULL DEFAULT 0
)"#;
const MYSQL_LOG: &str = "CREATE TABLE IF NOT EXISTS _prisma_migrations (
    id                      VARCHAR(36) PRIMARY KEY NOT NULL,
    checksum                VARCHAR(64) NOT NULL,
    finished_at             DATETIME(3),
    migration_name          VARCHAR(255) NOT NULL,
    logs                    TEXT,
    rolled_back_at          DATETIME(3),
    started_at              DATETIME(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
    applied_steps_count     INTEGER UNSIGNED NOT NULL DEFAULT 0
) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci";

impl Db {
    /// Opens the database. Of SQLite, this makes the file if there is none.
    pub async fn open(config: &Config, engine: &Path) -> Result<Self> {
        sqlx::any::install_default_drivers();
        let mysql = config.db_backend == "mysql";
        let url = if mysql {
            mysql_url(config, &config.db_name)
        } else {
            let file = std::path::absolute(engine.join("db.sqlite"))?;
            format!("sqlite://{}?mode=rwc", utf8_percent_encode(&file.to_string_lossy(), PLAIN))
        };
        // Only one can write to SQLite at a time anyway.
        let options = AnyPoolOptions::new().max_connections(if mysql { 10 } else { 1 });
        Ok(Db { pool: options.connect(&url).await?, mysql, verbose: config.db_verbose, _anchor: None })
    }

    /// A database of SQLite that nobody else sees, and that is gone with the process.
    pub async fn in_memory(engine: &Path) -> Result<Self> {
        sqlx::any::install_default_drivers();
        // Connections that go by the same name share it. It is there for as long as any of them is, so one always stays.
        let url = format!("sqlite://lc-{}?mode=memory", crate::uuid());
        let anchor = AnyConnection::connect(&url).await?;
        let pool = AnyPoolOptions::new().max_connections(1).connect(&url).await?;
        let db = Db { pool, mysql: false, verbose: false, _anchor: Some(Mutex::new(anchor)) };
        db.migrate(engine).await?;
        Ok(db)
    }

    fn query<'a>(&self, sql: &'a str, args: Vec<Arg>) -> Query<'a, Any, AnyArguments> {
        if self.verbose {
            println!("{sql}\n{args:?}");
        }
        args.into_iter().fold(sqlx::query(AssertSqlSafe(sql)), |query, arg| match arg {
            Arg::Int(v) => query.bind(v),
            Arg::Text(v) => query.bind(v),
            Arg::Bytes(v) => query.bind(v),
            Arg::Null => query.bind(None::<String>),
        })
    }
    /// Changes something, and tells how many rows that touched.
    pub async fn run(&self, sql: &str, args: Vec<Arg>) -> Result<u64> {
        Ok(self.query(sql, args).execute(&self.pool).await?.rows_affected())
    }
    /// Numbers have to be read as `CAST(x AS SIGNED)` and dates as `CAST(x AS CHAR)`: that is what both databases
    /// can tell without knowing the types of the other.
    pub async fn rows(&self, sql: &str, args: Vec<Arg>) -> Result<Vec<AnyRow>> {
        Ok(self.query(sql, args).fetch_all(&self.pool).await?)
    }
    pub async fn row(&self, sql: &str, args: Vec<Arg>) -> Result<Option<AnyRow>> {
        Ok(self.query(sql, args).fetch_optional(&self.pool).await?)
    }

    /// Brings the tables up to date, and notes that where Prisma does, so that the original's tools go on from here.
    pub async fn migrate(&self, engine: &Path) -> Result<usize> {
        let tables = if self.mysql { "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE()" } else { "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'" };
        let known = if self.mysql {
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = '_prisma_migrations'"
        } else {
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_prisma_migrations'"
        };
        let count = async |sql| Ok::<i64, crate::Error>(self.rows(sql, vec![]).await?[0].try_get(0)?);
        if count(known).await? == 0 && count(tables).await? > 0 {
            return Err("The database has tables already, but nothing tells which version they are. Use an empty one, or let Prisma sort it out (prisma migrate resolve).".into());
        }
        self.run(if self.mysql { MYSQL_LOG } else { SQLITE_LOG }, vec![]).await?;
        let mut applied = Vec::new();
        for row in self.rows("SELECT migration_name, CAST(finished_at AS CHAR) FROM _prisma_migrations WHERE rolled_back_at IS NULL", vec![]).await? {
            let name: String = row.try_get(0)?;
            if row.try_get::<Option<String>, _>(1)?.is_none() {
                return Err(format!("The change {name} to the database failed before. Prisma can sort it out (prisma migrate resolve).").into());
            }
            applied.push(name);
        }
        let mut count = 0;
        for (name, script) in migrations(engine, self.mysql)? {
            if applied.contains(&name) {
                continue;
            }
            let now = || -> Arg {
                let now = lc_server::now();
                // That is how Prisma keeps dates there.
                if self.mysql { date::to_db(now).into() } else { now.into() }
            };
            let sum: String = Sha256::digest(&script).iter().map(|b| format!("{b:02x}")).collect();
            let id = crate::uuid();
            self.run("INSERT INTO _prisma_migrations (id, checksum, migration_name, started_at) VALUES (?, ?, ?, ?)", args![id.as_str(), sum, name.as_str(), now()]).await?;
            sqlx::raw_sql(AssertSqlSafe(script)).execute(&self.pool).await.map_err(|e| format!("{name}: {e}"))?;
            self.run("UPDATE _prisma_migrations SET finished_at = ?, applied_steps_count = 1 WHERE id = ?", args![now(), id]).await?;
            count += 1;
        }
        Ok(count)
    }
}

/// Makes the database if there is none yet, with all its tables.
pub async fn prepare(config: &Config, engine: &Path) -> Result<Db> {
    if config.db_backend == "mysql" {
        sqlx::any::install_default_drivers();
        let pool = AnyPoolOptions::new().max_connections(1).connect(&mysql_url(config, "")).await?;
        let name = config.db_name.replace('`', "``");
        sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE IF NOT EXISTS `{name}`"))).execute(&pool).await?;
        pool.close().await;
    }
    let db = Db::open(config, engine).await?;
    if db.migrate(engine).await? > 0 {
        println!("The database is ready");
    }
    Ok(db)
}

/// Whether MySQL can be reached with these settings, and what to say about that.
pub async fn test(config: &Config) -> (bool, String) {
    sqlx::any::install_default_drivers();
    let options = AnyPoolOptions::new().max_connections(1).acquire_timeout(std::time::Duration::from_secs(5));
    let connected = options.connect(&mysql_url(config, &config.db_name)).await;
    match connected {
        Ok(_) => (true, "Connected.".into()),
        Err(sqlx::Error::Database(e)) => match e.code().as_deref() {
            // An unknown database, and refusals for it or for the user.
            Some("42000") if e.message().contains("Unknown database") => (true, format!("Connected. The database \"{}\" will be created when you save.", config.db_name)),
            Some("28000" | "42000") => (false, "The database refused this username and password.".into()),
            _ => (false, e.message().into()),
        },
        Err(sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut) => {
            (false, format!("No database answered at {}:{}. Check that it is running and the address is right.", config.db_host, config.db_port))
        }
        Err(e) => (false, e.to_string()),
    }
}
