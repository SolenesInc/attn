use std::time::SystemTime;

use attn_foundation::protocol;
use attn_rt::golang;
use rusqlite::{Row, params};

use crate::error::Result;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// A push that waits to be sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldPhonePush {
    pub fact: String,
    pub subject: String,
    pub kind: String,
    pub episode: String,
    pub turn_opened_at: Option<SystemTime>,
    pub state_since: Option<SystemTime>,
}

fn stored_time(text: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(text).filter(|at| *at != golang::zero_time())
}

fn held(row: &Row) -> rusqlite::Result<HeldPhonePush> {
    let (opened, since): (String, String) = (row.get(4)?, row.get(5)?);
    Ok(HeldPhonePush {
        fact: row.get(0)?,
        subject: row.get(1)?,
        kind: row.get(2)?,
        episode: row.get(3)?,
        turn_opened_at: stored_time(&opened),
        state_since: stored_time(&since),
    })
}

impl Store {
    pub async fn held_phone_pushes(&self) -> Result<Vec<HeldPhonePush>> {
        let list = |files: &Files| {
            let query = "SELECT fact, subject, kind, episode, turn_opened_at, state_since FROM held_phone_pushes ORDER BY rowid";
            Ok(files.home().all(query, [], held)?)
        };
        self.0.read(list).await
    }

    pub async fn hold_phone_push(&self, h: HeldPhonePush) -> Result<()> {
        let hold = move |files: &mut Files| {
            let stamp = |at: Option<SystemTime>| at.map(protocol::timestamp).unwrap_or_default();
            files.home().exec(
                "INSERT INTO held_phone_pushes (fact, subject, kind, episode, turn_opened_at, state_since) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (fact, subject) DO UPDATE SET kind = excluded.kind, episode = excluded.episode, turn_opened_at = excluded.turn_opened_at, state_since = excluded.state_since",
                params![
                    h.fact,
                    h.subject,
                    h.kind,
                    h.episode,
                    stamp(h.turn_opened_at),
                    stamp(h.state_since)
                ],
            )?;
            Ok(())
        };
        self.0.locked(hold).await
    }

    pub async fn forget_held_phone_push(&self, fact: &str, subject: &str) -> Result<()> {
        let args = [fact, subject].map(str::to_string);
        let forget = move |files: &mut Files| {
            files.home().exec(
                "DELETE FROM held_phone_pushes WHERE fact = ? AND subject = ?",
                args,
            )?;
            Ok(())
        };
        self.0.locked(forget).await
    }

    /// Those of all profiles.
    pub async fn forget_held_phone_pushes(&self) -> Result<()> {
        let forget = |files: &mut Files| {
            files.home().exec("DELETE FROM held_phone_pushes", [])?;
            Ok(())
        };
        self.0.locked(forget).await
    }
}
