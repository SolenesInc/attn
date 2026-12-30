use std::time::SystemTime;

use attn_protocol::Session;
use attn_rt::bus::Event;
use rusqlite::{OptionalExtension, params};

use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;
use crate::timestamps::{parse_store_time, turn_stamp};

/// The line that tells what a session is doing, and how far its transcript was read for that.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionActivity {
    pub line: String,
    pub at: Option<SystemTime>,
    pub cursor: String,
}

/// A line without its moment is none.
pub(crate) fn apply_activity(session: &mut Session, line: Option<String>, stamp: Option<String>) {
    (session.activity, session.activity_at) = line.zip(stamp).unzip();
}

impl Store {
    pub(crate) async fn session_activity(&self, id: &str) -> SessionActivity {
        let failed = format!("GetSessionActivity: read failed for session {id}");
        let id = id.to_string();
        let read = move |files: &Files| {
            let activity = files.of_session(&id).0.one(
                "SELECT activity, activity_at, activity_cursor FROM sessions WHERE id = ?",
                [&id],
                |row| {
                    Ok(SessionActivity {
                        line: row.get(0)?,
                        at: parse_store_time(&row.get::<String>(1)?),
                        cursor: row.get(2)?,
                    })
                },
            );
            Ok(activity.optional()?.unwrap_or_default())
        };
        self.0.or_log(failed, self.0.read(read).await)
    }

    /// An empty line takes the moment and the cursor away too. False for a session that is not open.
    pub async fn update_session_activity(
        &self,
        id: &str,
        line: &str,
        at: Option<SystemTime>,
        cursor: &str,
        facts: Vec<Event>,
    ) -> bool {
        self.update_activity(id, None, line, at, cursor, facts)
            .await
    }

    /// The same, unless the session is in another conversation by now.
    pub async fn update_session_activity_for_conversation(
        &self,
        id: &str,
        resume_id: &str,
        line: &str,
        at: Option<SystemTime>,
        cursor: &str,
        facts: Vec<Event>,
    ) -> bool {
        self.update_activity(id, Some(resume_id), line, at, cursor, facts)
            .await
    }

    async fn update_activity(
        &self,
        id: &str,
        resume_id: Option<&str>,
        line: &str,
        at: Option<SystemTime>,
        cursor: &str,
        facts: Vec<Event>,
    ) -> bool {
        let failed = format!("UpdateSessionActivity: failed for session {id}");
        let (stamp, cursor) = match line {
            "" => (String::new(), ""),
            _ => (turn_stamp(at), cursor),
        };
        let [id, line, cursor] = [id, line, cursor].map(str::to_string);
        let resume = resume_id.map(|resume| resume.trim().to_string());
        let update = move |files: &mut Files| {
            let query = "UPDATE sessions SET activity = ?, activity_at = ?, activity_cursor = ? WHERE id = ? AND closed_at = ''";
            let updated = match resume {
                None => files.exec_with_facts_if_changed(
                    query,
                    params![line, stamp, cursor, id],
                    &facts,
                ),
                Some(resume) => files.exec_with_facts_if_changed(
                    &format!("{query} AND resume_session_id = ?"),
                    params![line, stamp, cursor, id, resume],
                    &facts,
                ),
            };
            Ok(updated? == 1)
        };
        self.0.or_log(failed, self.0.locked(update).await)
    }

    pub async fn set_session_activity_cursor(&self, id: &str, cursor: &str) -> bool {
        self.set_activity_cursor(id, None, cursor).await
    }

    pub async fn set_session_activity_cursor_for_conversation(
        &self,
        id: &str,
        resume_id: &str,
        cursor: &str,
    ) -> bool {
        self.set_activity_cursor(id, Some(resume_id), cursor).await
    }

    async fn set_activity_cursor(&self, id: &str, resume_id: Option<&str>, cursor: &str) -> bool {
        let failed = format!("SetSessionActivityCursor: failed for session {id}");
        let (id, cursor) = (id.to_string(), cursor.to_string());
        let resume = resume_id.map(|resume| resume.trim().to_string());
        let set = move |files: &mut Files| {
            let query = "UPDATE sessions SET activity_cursor = ? WHERE id = ? AND closed_at = ''";
            let updated = match resume {
                None => files.home().exec(query, [&cursor, &id]),
                Some(resume) => files.home().exec(
                    &format!("{query} AND resume_session_id = ?"),
                    [&cursor, &id, &resume],
                ),
            };
            Ok(updated? == 1)
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }
}
