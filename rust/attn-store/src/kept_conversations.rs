use std::time::SystemTime;

use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::error::Result;
use crate::files::Files;
use crate::session_labels::SessionLabels;
use crate::session_ledger::LEDGER_AT;
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

/// A transcript of which attn holds a copy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeptConversation {
    pub resume_id: String,
    pub agent: String,
    pub source_path: String,
    pub bytes: i64,
    pub stored_bytes: i64,
    pub copied_at: Option<SystemTime>,
    pub released_at: Option<SystemTime>,
    pub deleted_at: Option<SystemTime>,
    pub deleted_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationPin {
    pub agent: String,
    pub resume_id: String,
    pub session_id: SessionID,
    pub pinned_at: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationSession {
    pub id: SessionID,
    pub label: String,
    pub agent: String,
    pub resume_id: String,
    pub profile_id: String,
}

const COLUMNS: &str = "resume_id, agent, source_path, bytes, stored_bytes, copied_at, released_at, deleted_at, deleted_by";

fn instant(row: &Row, column: usize) -> rusqlite::Result<Option<SystemTime>> {
    Ok(parse_store_time(&row.get::<String>(column)?))
}

fn kept_conversation(row: &Row) -> rusqlite::Result<KeptConversation> {
    Ok(KeptConversation {
        resume_id: row.get(0)?,
        agent: row.get(1)?,
        source_path: row.get(2)?,
        bytes: row.get(3)?,
        stored_bytes: row.get(4)?,
        copied_at: instant(row, 5)?,
        released_at: instant(row, 6)?,
        deleted_at: instant(row, 7)?,
        deleted_by: row.get(8)?,
    })
}

fn stored(at: Option<SystemTime>) -> String {
    at.map(golang::rfc3339_nano).unwrap_or_default()
}

fn conversation_session(row: &Row) -> rusqlite::Result<ConversationSession> {
    let text = |column| row.get::<String>(column);
    let labels = SessionLabels {
        user_label: text(1)?,
        harness_title: text(2)?,
    };
    let (id, agent) = (text(0)?, text(3)?);
    Ok(ConversationSession {
        label: labels.shown(&id, &text(4)?, &agent),
        id: SessionID::new(id),
        agent,
        resume_id: text(5)?,
        profile_id: text(6)?,
    })
}

impl Store {
    pub async fn kept_conversation(
        &self,
        agent: &str,
        resume_id: &str,
    ) -> Option<KeptConversation> {
        let key = [agent, resume_id].map(str::to_string);
        let read = move |files: &Files| {
            let query =
                format!("SELECT {COLUMNS} FROM kept_conversations WHERE agent=? AND resume_id=?");
            let kept = files
                .home()
                .one(&query, params_from_iter(&key), kept_conversation);
            Ok(kept.optional()?)
        };
        self.0.or_log("kept conversation", self.0.read(read).await)
    }

    pub async fn kept_conversations(&self) -> Result<Vec<KeptConversation>> {
        let query = format!("SELECT {COLUMNS} FROM kept_conversations");
        self.0
            .read(move |files| Ok(files.home().all(&query, [], kept_conversation)?))
            .await
    }

    pub async fn put_kept_conversation(&self, kept: KeptConversation) -> Result<()> {
        let put = move |files: &mut Files| {
            files.home().exec(
                &format!("INSERT INTO kept_conversations ({COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
 ON CONFLICT(agent, resume_id) DO UPDATE SET source_path=excluded.source_path, bytes=excluded.bytes, stored_bytes=excluded.stored_bytes,
 copied_at=excluded.copied_at, released_at=excluded.released_at, deleted_at=excluded.deleted_at, deleted_by=excluded.deleted_by"),
                params![
                    kept.resume_id,
                    kept.agent,
                    kept.source_path,
                    kept.bytes,
                    kept.stored_bytes,
                    stored(kept.copied_at),
                    stored(kept.released_at),
                    stored(kept.deleted_at),
                    kept.deleted_by
                ],
            )?;
            Ok(())
        };
        self.0.locked(put).await
    }

    /// False when it was released or deleted before.
    pub async fn release_kept_conversation(
        &self,
        agent: &str,
        resume_id: &str,
        at: SystemTime,
    ) -> bool {
        self.set_released(
            "UPDATE kept_conversations SET released_at=? WHERE agent=? AND resume_id=? AND released_at='' AND deleted_at=''",
            [&golang::rfc3339_nano(at), agent, resume_id],
        )
        .await
    }

    /// Takes a release back. False when there was none, or the copy is deleted.
    pub async fn retain_kept_conversation(&self, agent: &str, resume_id: &str) -> bool {
        self.set_released(
            "UPDATE kept_conversations SET released_at=? WHERE agent=? AND resume_id=? AND released_at!='' AND deleted_at=''",
            ["", agent, resume_id],
        )
        .await
    }

    async fn set_released(&self, query: &'static str, given: [&str; 3]) -> bool {
        let given = given.map(str::to_string);
        let set = move |files: &mut Files| {
            let updated = files.home().exec(query, params_from_iter(&given))?;
            Ok(updated > 0)
        };
        self.0
            .or_log("kept conversation update", self.0.locked(set).await)
    }

    pub async fn tombstone_kept_conversation(
        &self,
        agent: &str,
        resume_id: &str,
        at: SystemTime,
        by: &str,
    ) -> Result<()> {
        let given = [&golang::rfc3339_nano(at), by, agent, resume_id].map(str::to_string);
        self.change(
            "UPDATE kept_conversations SET deleted_at=?, deleted_by=? WHERE agent=? AND resume_id=? AND deleted_at=''",
            given,
            Vec::new(),
        )
        .await
    }

    pub async fn pin_conversation(
        &self,
        agent: &str,
        resume_id: &str,
        session_id: &str,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let given = [agent, resume_id, session_id, &golang::rfc3339_nano(at)].map(str::to_string);
        self.change(
            "INSERT INTO kept_conversation_pins (agent, resume_id, session_id, pinned_at) VALUES (?, ?, ?, ?)
 ON CONFLICT(agent, resume_id) DO UPDATE SET session_id=excluded.session_id",
            given,
            facts,
        )
        .await
    }

    pub async fn unpin_conversation(
        &self,
        agent: &str,
        resume_id: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.change(
            "DELETE FROM kept_conversation_pins WHERE agent=? AND resume_id=?",
            [agent, resume_id].map(str::to_string),
            facts,
        )
        .await
    }

    async fn change<const N: usize>(
        &self,
        query: &'static str,
        given: [String; N],
        facts: Vec<Event>,
    ) -> Result<()> {
        let change = move |files: &mut Files| {
            files.exec_with_facts(query, params_from_iter(&given), &facts)?;
            Ok(())
        };
        self.0.locked(change).await
    }

    /// For the user: the pin goes, and the copy counts as deleted.
    pub async fn forget_kept_conversation(
        &self,
        agent: &str,
        resume_id: &str,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let [agent, resume] = [agent, resume_id].map(str::to_string);
        let forget = move |files: &mut Files| {
            let tx = files.begin()?;
            tx.exec(
                "DELETE FROM kept_conversation_pins WHERE agent=? AND resume_id=?",
                [&agent, &resume],
            )?;
            tx.exec(
                "UPDATE kept_conversations SET deleted_at=?, deleted_by='user' WHERE agent=? AND resume_id=? AND deleted_at=''",
                [&golang::rfc3339_nano(at), &agent, &resume],
            )?;
            files.append_home_facts(&facts)?;
            Ok(tx.commit()?)
        };
        self.0.locked(forget).await
    }

    pub async fn conversation_pins(&self) -> Result<Vec<ConversationPin>> {
        let read = |files: &Files| {
            let query =
                "SELECT agent, resume_id, session_id, pinned_at FROM kept_conversation_pins";
            Ok(files.home().all(query, [], |row| {
                Ok(ConversationPin {
                    agent: row.get(0)?,
                    resume_id: row.get(1)?,
                    session_id: row.scalar(2)?,
                    pinned_at: instant(row, 3)?,
                })
            })?)
        };
        self.0.read(read).await
    }

    /// The sessions that a conversation or a session names, or for "" those of every conversation that is kept or pinned.
    /// The last one used is first.
    pub async fn conversation_sessions(
        &self,
        identifier: &str,
    ) -> Result<Vec<ConversationSession>> {
        let identifier = identifier.to_string();
        let read = move |files: &Files| {
            let (chosen, given) = match &*identifier {
                "" => (
                    "EXISTS (SELECT 1 FROM kept_conversations k WHERE k.agent=sessions.agent AND k.resume_id=sessions.resume_session_id) OR EXISTS (SELECT 1 FROM kept_conversation_pins p WHERE p.agent=sessions.agent AND p.resume_id=sessions.resume_session_id)",
                    vec![],
                ),
                id => ("(id=? OR resume_session_id=?)", vec![id, id]),
            };
            let query = format!(
                "SELECT id, user_label, harness_title, agent, directory, resume_session_id, profile_id FROM sessions_with_runtime AS sessions WHERE {chosen} ORDER BY {LEDGER_AT} DESC, id DESC"
            );
            Ok(files
                .home()
                .all(&query, params_from_iter(given), conversation_session)?)
        };
        self.0.read(read).await
    }
}
