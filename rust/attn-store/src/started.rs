use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_protocol::SessionID;
use attn_rt::{gojson, golang};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Doing, Result, StoreError};
use crate::files::Files;
use crate::profiles::load_live_profile;
use crate::session_ledger::session_is_closed;
use crate::sql::Sql;
use crate::store::{Shared, Store};
use crate::store_sessions::LaunchIntent;

/// The parents that were read at a count of the writes to the sessions (`Writes::session_rows`).
#[derive(Default)]
pub(crate) struct StartedSessions(Option<(u64, Arc<HashMap<SessionID, SessionID>>)>);

impl StartedSessions {
    fn at(&self, generation: u64) -> Option<Arc<HashMap<SessionID, SessionID>>> {
        let (read_at, above) = self.0.as_ref()?;
        (*read_at == generation).then(|| above.clone())
    }
}

/// A conversation that a server started under a session, to be given a session of its own.
#[derive(Default)]
pub struct StartedConversation {
    pub id: SessionID,
    pub parent: SessionID,
    pub conversation: String,
    pub harness_title: String,
    pub reopen: bool,
    /// Asked under the store's lock, so it may only read memory.
    pub can_reopen: Option<Box<dyn Fn(&str) -> bool + Send>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartOutcome {
    pub session: SessionID,
    pub created: bool,
    pub reopened: bool,
}

struct LiveAnchor {
    id: SessionID,
    profile: String,
    agent: String,
    host: String,
}

fn inherited_launch_intent(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let Ok(mut intent) = gojson::parse::<LaunchIntent>(raw.as_bytes()) else {
        return String::new();
    };
    intent.command = None;
    intent.unattended_launch = Default::default();
    golang::json(&intent).unwrap_or_default()
}

fn load_anchor_row(
    conn: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(String, String, String, String, String)>> {
    conn.one(
        "SELECT profile_id, agent, host, closed_at, started_by FROM sessions WHERE id = ?",
        [id],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )
    .optional()
}

fn resolve_live_anchor(conn: &Connection, parent: &str) -> rusqlite::Result<Option<LiveAnchor>> {
    let Some((profile, agent, host, closed_at, mut next)) = load_anchor_row(conn, parent)? else {
        return Ok(None);
    };
    if closed_at.is_empty() {
        return Ok(Some(LiveAnchor {
            id: SessionID::new(parent),
            profile,
            agent,
            host,
        }));
    }
    let mut seen = HashSet::from([parent.to_string()]);
    while !next.is_empty() && seen.insert(next.clone()) {
        let current = next;
        let Some((cand_profile, _cand_agent, cand_host, cand_closed, cand_parent)) =
            load_anchor_row(conn, &current)?
        else {
            return Ok(None);
        };
        if cand_profile != profile || cand_host != host {
            return Ok(None);
        }
        if cand_closed.is_empty() {
            return Ok(Some(LiveAnchor {
                id: SessionID::new(current),
                profile,
                agent,
                host,
            }));
        }
        next = cand_parent;
    }
    Ok(None)
}

fn record_started_title(tx: &Connection, id: &str, title: &str, at: &str) -> Result<()> {
    if title.is_empty() {
        return Ok(());
    }
    tx.exec(
        "INSERT INTO session_runtime (session_id, harness_title, state_since, state_updated_at, last_seen)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(session_id) DO UPDATE SET harness_title = excluded.harness_title",
        [id, title, at, at, at],
    )
    .doing(|| format!("record the title of started session {id}"))?;
    Ok(())
}

fn start(
    tx: &Connection,
    s: &StartedConversation,
    created_at: String,
) -> Result<(StartOutcome, bool)> {
    let conversation = &s.conversation;
    let under = || format!("start under session {}", s.parent);
    let Some(anchor) = resolve_live_anchor(tx, s.parent.as_str()).doing(under)? else {
        return Err(session_is_closed().context(under()));
    };
    let LiveAnchor {
        id: _,
        profile,
        agent,
        host,
    } = anchor;

    let holder = params![profile, agent, host, conversation];
    let existing: Option<SessionID> = tx
        .scalar_value(
            "SELECT id FROM sessions WHERE profile_id = ? AND agent = ? AND host = ? AND resume_session_id = ? AND closed_at = '' LIMIT 1",
            holder,
        )
        .optional()
        .doing(|| format!("check existing holder of {conversation}"))?;
    if let Some(session) = existing {
        let outcome = StartOutcome {
            session,
            ..StartOutcome::default()
        };
        return Ok((outcome, false));
    }

    let other: Option<String> = tx
        .value(
            "SELECT profile_id FROM sessions WHERE profile_id != ? AND agent = ? AND host = ? AND resume_session_id = ? AND closed_at = '' LIMIT 1",
            holder,
        )
        .optional()
        .doing(|| format!("check cross-profile holder of {conversation}"))?;
    if let Some(other) = other {
        return Err(StoreError::new(format!(
            "conversation {conversation} is open in a session of profile {other}"
        )));
    }

    let closed: Option<SessionID> = tx
        .scalar_value(
            "SELECT id FROM sessions WHERE profile_id = ? AND agent = ? AND host = ? AND resume_session_id = ? AND closed_at <> '' ORDER BY closed_at DESC LIMIT 1",
            holder,
        )
        .optional()
        .doing(|| format!("check closed holder of {conversation}"))?;
    if let Some(closed) = closed {
        let nothing = (StartOutcome::default(), false);
        if !s.reopen {
            return Ok(nothing);
        }
        let closing: bool = tx
            .value(
                "SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)",
                [closed.as_str()],
            )
            .doing(|| format!("check teardown of {closed}"))?;
        if closing
            || s.can_reopen
                .as_ref()
                .is_some_and(|can| !can(closed.as_str()))
        {
            return Ok(nothing);
        }
        let reopening = || format!("reopen started session {closed}");
        if !profile.is_empty() {
            load_live_profile(tx, &profile).doing(reopening)?;
        }
        tx.exec(
            "
			UPDATE sessions
			SET closed_at = '', closed_by = '', close_reason = '', closed_intentionally_at = '', lifetime = 'server'
			WHERE id = ?",
            [closed.as_str()],
        )
        .doing(reopening)?;
        tx.exec(
            "DELETE FROM session_exit_screens WHERE session_id = ?",
            [closed.as_str()],
        )
        .doing(|| format!("clear exit screen of {closed}"))?;
        record_started_title(tx, closed.as_str(), &s.harness_title, &created_at)?;
        let outcome = StartOutcome {
            session: closed,
            reopened: true,
            created: false,
        };
        return Ok((outcome, true));
    }

    if !profile.is_empty() {
        load_live_profile(tx, &profile).doing(|| format!("start conversation {conversation}"))?;
    }
    let raw_intent: String = tx
        .value(
            "SELECT launch_intent FROM sessions WHERE id = ?",
            [s.parent.as_str()],
        )
        .optional()
        .doing(|| format!("read launch intent of {}", s.parent))?
        .unwrap_or_default();
    let launch_intent = inherited_launch_intent(&raw_intent);
    tx.exec(
        "
		INSERT INTO sessions (
			id, user_label, agent, kind, directory, profile_id, launched_at, context_window_cap,
			resume_session_id, launch_intent, priority, created_at, host, lifetime, started_by
		)
		SELECT ?, '', agent, kind, directory, profile_id, '', context_window_cap,
			?, ?, priority, ?, host, 'server', ?
		FROM sessions WHERE id = ?",
        params![
            s.id.as_str(),
            conversation,
            launch_intent,
            created_at,
            s.parent.as_str(),
            s.parent.as_str()
        ],
    )
    .doing(|| format!("insert started session {}", s.id))?;
    record_started_title(tx, s.id.as_str(), &s.harness_title, &created_at)?;
    let outcome = StartOutcome {
        session: s.id.clone(),
        created: true,
        reopened: false,
    };
    Ok((outcome, true))
}

impl Store {
    pub async fn commit_started_conversation(
        &self,
        mut started: StartedConversation,
    ) -> Result<StartOutcome> {
        started.conversation = started.conversation.trim().to_string();
        started.harness_title = started.harness_title.trim().to_string();
        let s = &started;
        if s.id.is_empty() || s.parent.is_empty() || s.conversation.is_empty() {
            return Err(StoreError::new(
                "start server conversation: id, parent and conversation are required",
            ));
        }
        self.0
            .locked(move |files| {
                let tx = files
                    .begin()
                    .doing(|| format!("start conversation {}", started.conversation))?;
                let at = golang::rfc3339_nano(files.store.clock.wall());
                let (outcome, wrote) = start(&tx, &started, at)?;
                if wrote {
                    let doing = if outcome.reopened {
                        "reopen started session"
                    } else {
                        "insert started session"
                    };
                    tx.commit()
                        .doing(|| format!("{doing} {}", outcome.session))?;
                }
                Ok(outcome)
            })
            .await
    }

    pub async fn record_started_title(&self, id: &SessionID, title: &str) -> Result<()> {
        let (id, title) = (id.to_string(), title.trim().to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let at = golang::rfc3339_nano(files.store.clock.wall());
                record_started_title(&tx, &id, &title, &at)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn started_live_anchor(&self, parent: &str) -> Option<SessionID> {
        let parent = parent.trim().to_string();
        if parent.is_empty() {
            return None;
        }
        let read = move |files: &Files| {
            let (first, copied) = files.of_session(&parent);
            if let Some(anchor) = resolve_live_anchor(first, &parent)? {
                return Ok(Some(anchor.id));
            }
            if copied {
                return Ok(None);
            }
            if let Some(mirror) = files.mirror()
                && let Some(anchor) = resolve_live_anchor(mirror, &parent)?
            {
                return Ok(Some(anchor.id));
            }
            Ok(None)
        };
        self.0.read(read).await.ok().flatten()
    }

    pub async fn session_started_by(&self, id: &str) -> SessionID {
        let id = id.trim().to_string();
        if id.is_empty() {
            return SessionID::default();
        }
        let read = move |files: &Files| {
            let query = "SELECT started_by FROM sessions WHERE id = ?";
            let (first, _) = files.of_session(&id);
            if let Some(parent) = first.scalar_value::<SessionID>(query, [&id]).optional()? {
                return Ok(parent);
            }
            Ok(files
                .home()
                .scalar_value::<SessionID>(query, [&id])
                .optional()?
                .unwrap_or_default())
        };
        self.0.read(read).await.unwrap_or_default()
    }

    /// The session above each one that a server started, also of those that closed.
    pub async fn started_sessions(&self) -> Arc<HashMap<SessionID, SessionID>> {
        let now = |shared: &Shared| shared.writes.session_rows();
        if let Some(known) = self.0.started_sessions.lock().at(now(&self.0)) {
            return known;
        }
        let read = move |files: &Files| {
            let query = "SELECT id, started_by FROM sessions WHERE started_by <> ''";
            let generation = now(files.store);
            let mut found = HashMap::new();
            for conn in files.all() {
                let pairs = conn.all(query, [], |row| Ok((row.scalar(0)?, row.scalar(1)?)))?;
                found.extend(pairs);
            }
            let above = Arc::new(found);
            *files.store.started_sessions.lock() =
                StartedSessions(Some((generation, above.clone())));
            Ok(above)
        };
        let doing = "read which session started which";
        self.0.or_log(doing, self.0.read(read).await)
    }
}

#[cfg(test)]
mod tests {
    use super::inherited_launch_intent;

    #[test]
    fn inherited_launch_intent_strips_command_and_unattended_launch() {
        let cases = [
            ("", ""),
            ("   ", ""),
            ("not-json", ""),
            (
                r#"{"model":"m","agent_tools":true,"command":{"argv":["attnx"]},"unattended_launch":{"kind":"delegation","id":"d1"}}"#,
                r#"{"model":"m","agent_tools":true}"#,
            ),
            (
                r#"{"yolo_mode":true,"effort":"high","asks":true}"#,
                r#"{"yolo_mode":true,"effort":"high","asks":true}"#,
            ),
        ];
        for (input, want) in cases {
            assert_eq!(inherited_launch_intent(input), want, "input={input:?}");
        }
    }
}
