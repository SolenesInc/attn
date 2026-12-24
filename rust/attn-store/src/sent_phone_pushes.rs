use rusqlite::{Connection, params};
use serde::Serialize;

use crate::error::Result;
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Store;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SentPhonePush {
    pub id: String,
    pub profile_id: String,
    pub session_id: String,
    pub phone_id: String,
    pub sent_at_ms: i64,
    pub inline_reply: bool,
}

fn sent_push(row: &Row) -> rusqlite::Result<SentPhonePush> {
    Ok(SentPhonePush {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        session_id: row.get(2)?,
        phone_id: row.get(3)?,
        sent_at_ms: row.get(4)?,
        inline_reply: row.get(5)?,
    })
}

fn query_sent_phone_pushes(
    conn: &Connection,
    query: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<SentPhonePush>> {
    Ok(conn.all(query, args, sent_push)?)
}

impl Store {
    pub async fn record_sent_phone_push(&self, p: SentPhonePush) -> Result<()> {
        let record = move |files: &mut Files| {
            files.home().exec(
                "INSERT INTO sent_phone_pushes (id, profile_id, session_id, phone_id, sent_at_ms, inline_reply) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (id, profile_id, phone_id) DO UPDATE SET session_id = excluded.session_id, sent_at_ms = excluded.sent_at_ms, inline_reply = excluded.inline_reply",
                params![p.id, p.profile_id, p.session_id, p.phone_id, p.sent_at_ms, p.inline_reply],
            )?;
            Ok(())
        };
        self.0.locked(record).await
    }

    /// The pushes of that id, to the phones of all profiles.
    pub async fn sent_phone_pushes_for_id(&self, id: &str) -> Result<Vec<SentPhonePush>> {
        let id = id.to_string();
        let sent = move |files: &Files| {
            query_sent_phone_pushes(
                files.home(),
                "SELECT id, profile_id, session_id, phone_id, sent_at_ms, inline_reply
		FROM sent_phone_pushes WHERE id = ? ORDER BY profile_id, phone_id",
                [id],
            )
        };
        self.0.read(sent).await
    }

    /// The pushes about sessions, of all profiles.
    pub async fn sent_session_phone_pushes(&self) -> Result<Vec<SentPhonePush>> {
        let sent = |files: &Files| {
            query_sent_phone_pushes(
                files.home(),
                "SELECT id, profile_id, session_id, phone_id, sent_at_ms, inline_reply
		FROM sent_phone_pushes WHERE id >= 's:' AND id < 's;' ORDER BY id, profile_id, phone_id",
                [],
            )
        };
        self.0.read(sent).await
    }

    pub async fn delete_sent_phone_push(
        &self,
        id: &str,
        profile_id: &str,
        phone_id: &str,
    ) -> Result<()> {
        let args = [id, profile_id, phone_id].map(str::to_string);
        let delete = move |files: &mut Files| {
            files.home().exec(
                "DELETE FROM sent_phone_pushes WHERE id = ? AND profile_id = ? AND phone_id = ?",
                args,
            )?;
            Ok(())
        };
        self.0.locked(delete).await
    }

    pub async fn prune_sent_phone_pushes_before(&self, cutoff_ms: i64) -> Result<()> {
        let prune = move |files: &mut Files| {
            files.home().exec(
                "DELETE FROM sent_phone_pushes WHERE sent_at_ms < ?",
                [cutoff_ms],
            )?;
            Ok(())
        };
        self.0.locked(prune).await
    }
}
