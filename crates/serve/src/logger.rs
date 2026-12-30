//! The logger server: keeps what happens on the worlds.

use crate::{
    Result, args, date,
    db::Db,
    service::{Fields, Peer, Service},
};
use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use serde_json::Value;
use std::sync::Arc;

pub struct Logger {
    db: Arc<Db>,
}

impl Logger {
    pub fn new(db: Arc<Db>) -> Arc<Self> {
        Arc::new(Logger { db })
    }
    /// Many rows at once, for as many as a statement can take.
    async fn insert(&self, into: &str, columns: usize, rows: Vec<Vec<crate::db::Arg>>) -> Result {
        let row = format!("({})", vec!["?"; columns].join(", "));
        for rows in rows.chunks(500) {
            let sql = format!("INSERT INTO {into} VALUES {}", vec![row.as_str(); rows.len()].join(", "));
            self.db.run(&sql, rows.concat()).await?;
        }
        Ok(())
    }
}

fn list<'a>(message: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    message[key].as_array().ok_or_else(|| format!("{key} is missing").into())
}

impl Service for Logger {
    const NAME: &str = "logger";
    type State = ();

    async fn handle(self: &Arc<Self>, _: &mut (), _: &Peer, m: &Value) -> Result {
        match m.text("type")? {
            "session_log" => {
                let row = |l: &Value| Ok(args![l.text("session_uuid")?, date::to_db(l.int("timestamp")?), l.int("coord")?, l.text("event")?, l.int("event_type")?]);
                let rows = list(m, "logs")?.iter().map(row).collect::<Result<_>>()?;
                self.insert("session_log (session_uuid, timestamp, coord, event, event_type)", 5, rows).await
            }
            "wealth_event" => {
                let row = |e: &Value| {
                    let given = &e["recipient_items"];
                    Ok(args![
                        e.text("session_uuid")?,
                        date::to_db(e.int("timestamp")?),
                        e.int("coord")?,
                        e.int("event_type")?,
                        e["account_items"].to_string(),
                        e.int("account_value")?,
                        e["recipient_session"].as_str(),
                        (!given.is_null()).then(|| given.to_string()),
                        e["recipient_value"].as_i64(),
                    ])
                };
                let rows = list(m, "events")?.iter().map(row).collect::<Result<_>>()?;
                let into = "session_wealth (session_uuid, timestamp, coord, event_type, account_items, account_value, recipient_session, recipient_items, recipient_value)";
                self.insert(into, 9, rows).await
            }
            "report" => {
                let row = args![m.text("session_uuid")?, date::to_db(m.int("timestamp")?), m.int("coord")?, m.text("offender")?, m.int("reason")?];
                self.insert("report (session_uuid, timestamp, coord, offender, reason)", 5, vec![row]).await
            }
            "input_track" => {
                let row = args![m.text("session_uuid")?, date::to_db(m.int("timestamp")?), BASE64.decode(m.text("buf")?)?];
                self.insert("input_report (session_uuid, timestamp, data)", 3, vec![row]).await
            }
            other => Err(format!("nobody knows {other}").into()),
        }
    }
}
