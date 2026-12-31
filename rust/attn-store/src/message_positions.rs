//! How far each session's messages are published, and the chats whose log waits for a last read.

use std::time::SystemTime;

use attn_rt::bus::Event;
use rusqlite::{OptionalExtension, params};

use crate::bus;
use crate::error::Result;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// The conversation under which a home keeps the last message that an outpost sent of a session.
const RECEIVED: &str = "received";

/// A chat that closes, until its log was read to the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLastRead {
    pub session_id: String,
    pub harness: String,
    pub profile_id: String,
    pub deletes_log: bool,
}

fn publish(
    files: &Files,
    session: &str,
    conversation: &str,
    cursor: &str,
    messages: &[Event],
    now: SystemTime,
) -> Result<()> {
    let tx = files.begin()?;
    bus::append(&tx, messages, now)?;
    tx.exec(
        "INSERT INTO session_message_positions (session_id, conversation, cursor) VALUES (?, ?, ?)
		ON CONFLICT (session_id, conversation) DO UPDATE SET cursor = excluded.cursor",
        params![session, conversation, cursor],
    )?;
    Ok(tx.commit()?)
}

fn position(files: &Files, session: &str, conversation: &str) -> Result<String> {
    let stored = files.home().value(
        "SELECT cursor FROM session_message_positions WHERE session_id = ? AND conversation = ?",
        [session, conversation],
    );
    Ok(stored.optional()?.unwrap_or_default())
}

impl Store {
    /// The cursor after the last published message, or "" before the first.
    pub async fn message_position(&self, session: &str, conversation: &str) -> Result<String> {
        let (session, conversation) = (session.to_string(), conversation.to_string());
        self.0
            .read(move |files| position(files, &session, &conversation))
            .await
    }

    /// Saves the events of the messages up to the cursor, and the cursor, in one transaction.
    pub async fn publish_messages(
        &self,
        session: &str,
        conversation: &str,
        cursor: &str,
        messages: Vec<Event>,
        now: SystemTime,
    ) -> Result<()> {
        let (session, conversation) = (session.to_string(), conversation.to_string());
        let cursor = cursor.to_string();
        self.0
            .locked(move |files| publish(files, &session, &conversation, &cursor, &messages, now))
            .await
    }

    /// Publishes a message that an outpost sent. False when it is the last one that came, which the outpost sends again
    /// when it did not hear the answer.
    pub async fn receive_message(
        &self,
        session: &str,
        sent: &str,
        message: Event,
        now: SystemTime,
    ) -> Result<bool> {
        let (session, sent) = (session.to_string(), sent.to_string());
        self.0
            .locked(move |files| {
                if position(files, &session, RECEIVED)? == sent {
                    return Ok(false);
                }
                publish(files, &session, RECEIVED, &sent, &[message], now)?;
                Ok(true)
            })
            .await
    }

    pub async fn owe_chat_last_read(&self, owed: ChatLastRead) -> Result<()> {
        self.0
            .locked(move |files| {
                files.home().exec(
                    "INSERT INTO chat_last_reads (session_id, harness, profile_id, deletes_log) VALUES (?, ?, ?, ?)
		ON CONFLICT (session_id) DO UPDATE SET harness = excluded.harness, profile_id = excluded.profile_id, deletes_log = excluded.deletes_log",
                    params![owed.session_id, owed.harness, owed.profile_id, owed.deletes_log],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn forget_chat_last_read(&self, session: &str) -> Result<()> {
        let session = session.to_string();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "DELETE FROM chat_last_reads WHERE session_id = ?",
                    [session],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn chat_last_reads(&self) -> Result<Vec<ChatLastRead>> {
        self.0
            .read(|files| {
                let query = "SELECT session_id, harness, profile_id, deletes_log FROM chat_last_reads ORDER BY session_id";
                Ok(files.home().all(query, [], |row| {
                    Ok(ChatLastRead {
                        session_id: row.get(0)?,
                        harness: row.get(1)?,
                        profile_id: row.get(2)?,
                        deletes_log: row.get(3)?,
                    })
                })?)
            })
            .await
    }
}
