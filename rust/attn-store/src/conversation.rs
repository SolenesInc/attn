use std::time::SystemTime;

use attn_protocol::{SavedPath, SessionID};
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension};

use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;
use crate::timestamps::parse_store_time;

/// The conversation of its harness that a session is in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionConversation {
    pub native_id: String,
    pub transcript_path: SavedPath,
}

fn conversation_of(conn: &Connection, id: &str) -> rusqlite::Result<SessionConversation> {
    let query = "SELECT resume_session_id, transcript_path FROM sessions WHERE id = ?";
    let (native, path): (String, String) =
        conn.one(query, [id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(SessionConversation {
        native_id: native.trim().into(),
        transcript_path: SavedPath::new(path.trim()),
    })
}

/// Each answers whether the session's conversation changed.
impl Store {
    pub async fn transition_session_conversation(
        &self,
        id: &str,
        native_id: &str,
        transcript_path: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.transition(id, native_id, Some(transcript_path), false, facts)
            .await
    }

    /// Fails with `Kind::ConversationClaimed` when another open session of the profile is in the conversation.
    pub async fn claim_session_conversation(
        &self,
        id: &str,
        native_id: &str,
        transcript_path: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.transition(id, native_id, Some(transcript_path), true, facts)
            .await
    }

    /// For a conversation whose transcript is not known.
    pub async fn transition_session_resume_id(
        &self,
        id: &str,
        native_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.transition(id, native_id, None, false, facts).await
    }

    async fn transition(
        &self,
        id: &str,
        native_id: &str,
        transcript_path: Option<&str>,
        exclusive_in_profile: bool,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let [id, native] = [id, native_id].map(|text| text.trim().to_string());
        let path = transcript_path.map(|path| path.trim().to_string());
        if id.is_empty() || native.is_empty() || path.as_deref() == Some("") {
            return Ok(false);
        }
        let transition = move |files: &mut Files| {
            let tx = files.begin().doing(|| "begin conversation transition")?;
            let current = conversation_of(&tx, &id)
                .optional()
                .doing(|| format!("read conversation binding for session {id}"))?;
            let Some(current) = current else {
                tx.commit()
                    .doing(|| format!("commit closed-session conversation binding for {id}"))?;
                return Ok(false);
            };
            if exclusive_in_profile {
                let claimed: bool = tx
                    .value(
                        "SELECT EXISTS(SELECT 1 FROM sessions WHERE resume_session_id = ? AND id != ? AND closed_at = '' AND profile_id = (SELECT profile_id FROM sessions WHERE id = ?))",
                        [&native, &id, &id],
                    )
                    .doing(|| format!("check conversation claim for session {id}"))?;
                if claimed {
                    return Err(StoreError::of(
                        Kind::ConversationClaimed,
                        "conversation is bound to another open session",
                    ));
                }
            }
            let same = current.native_id == native;
            if same
                && path
                    .as_ref()
                    .is_none_or(|path| path.as_str() == current.transcript_path.as_unverified_str())
            {
                return Ok(false);
            }
            let query = match current.native_id.is_empty() || same {
                true => "UPDATE sessions SET resume_session_id = ?, transcript_path = ? WHERE id = ? AND closed_at = ''",
                false => {
                    "UPDATE sessions
			SET resume_session_id = ?, transcript_path = ?, activity = '', activity_at = '', activity_cursor = ''
			WHERE id = ? AND closed_at = ''"
                }
            };
            tx.exec(query, [&native, path.as_deref().unwrap_or_default(), &id])
                .doing(|| format!("update conversation binding for session {id}"))?;
            files.append_home_facts(&facts)?;
            tx.commit()
                .doing(|| format!("commit conversation transition for session {id}"))?;
            Ok(true)
        };
        self.0.locked(transition).await
    }
}

impl Store {
    pub(crate) async fn session_conversation(&self, id: &str) -> SessionConversation {
        let id = id.trim().to_string();
        let read = move |files: &Files| Ok(conversation_of(files.of_session(&id).0, &id)?);
        self.0.read(read).await.unwrap_or_default()
    }

    /// The other session of the profile and the machine that is in the conversation, an open one before a closed one. ""
    /// when there is none.
    pub async fn conversation_owner(&self, id: &str, native_id: &str) -> SessionID {
        let [id, native] = [id, native_id].map(|text| text.trim().to_string());
        let read = move |files: &Files| {
            Ok(files.of_session(&id).0.scalar_value(
                "SELECT id FROM sessions WHERE resume_session_id = ? AND id != ?
		AND profile_id = (SELECT profile_id FROM sessions WHERE id = ?)
 AND host = (SELECT host FROM sessions WHERE id = ?)
		ORDER BY closed_at = '' DESC, closed_at DESC LIMIT 1",
                [&native, &id, &id, &id],
            )?)
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn set_session_launched_at(&self, id: &str, launched_at: SystemTime) {
        let failed = format!("SetSessionLaunchedAt: failed for session {id}");
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let query = "UPDATE sessions SET launched_at = ? WHERE id = ? AND closed_at = ''";
            let at = golang::rfc3339_nano(launched_at);
            files.home().exec(query, [&at, &id])?;
            Ok(())
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }

    pub async fn session_launched_at(&self, id: &str) -> Option<SystemTime> {
        let id = id.to_string();
        let read = move |files: &Files| {
            let query = "SELECT launched_at FROM sessions WHERE id = ?";
            let at: String = files.of_session(&id).0.value(query, [&id])?;
            Ok(parse_store_time(&at))
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn conversations_open_in_many_sessions(&self) -> Vec<Vec<SessionID>> {
        let read = |files: &Files| {
            let rows: Vec<(SessionID, [String; 4])> = files.home().all(
                "WITH held AS (
			SELECT id, profile_id, agent, resume_session_id,
				CASE WHEN MAX(lifetime = 'server') OVER (PARTITION BY profile_id, agent, resume_session_id)
					THEN host ELSE '' END AS server_host
			FROM sessions WHERE closed_at = '' AND resume_session_id != '')
		SELECT id, profile_id, server_host, agent, resume_session_id FROM held
		WHERE (profile_id, server_host, agent, resume_session_id) IN (
			SELECT profile_id, server_host, agent, resume_session_id FROM held
			GROUP BY profile_id, server_host, agent, resume_session_id HAVING COUNT(*) > 1)
		ORDER BY profile_id, server_host, agent, resume_session_id, id",
                [],
                |row| {
                    let held = [row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?];
                    Ok((row.scalar(0)?, held))
                },
            )?;
            let groups = rows.chunk_by(|(_, one), (_, next)| one == next);
            let ids = |group: &[(SessionID, _)]| group.iter().map(|(id, _)| id.clone()).collect();
            Ok(groups.map(ids).collect())
        };
        self.0
            .or_log("ConversationsOpenInManySessions", self.0.read(read).await)
    }
}
