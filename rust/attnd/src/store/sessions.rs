use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::profiles::remove_session_placement;

use super::{Result, Store, StoreError, append_facts, now};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LaunchStep {
    pub kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub id: String,
    pub label: String,
    pub directory: String,
    pub agent: String,
    pub kind: String,
    pub profile_id: String,
    pub state: String,
    pub state_since: String,
    pub state_updated_at: String,
    pub last_seen: String,
    pub last_model_request_at: Option<String>,
    pub live: bool,
    pub launch: Option<Vec<LaunchStep>>,
    pub exit: Option<TerminalExit>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TerminalExit {
    pub at: String,
    pub code: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub signal: String,
}

#[derive(Debug, Clone, Default)]
pub struct ExitScreen {
    pub text: String,
    pub cols: i64,
    pub rows: i64,
    pub exit_code: i64,
    pub exit_signal: String,
    pub exited_at: String,
}

#[derive(Debug, Clone)]
pub struct SessionProfile {
    pub id: String,
    pub profile_id: String,
    pub open: bool,
}

#[derive(Debug, Clone)]
pub struct SessionClose {
    pub by: String,
    pub reason: String,
    pub fallback_label: String,
}

const SESSION_COLUMNS: &str = "s.id, s.user_label, s.directory, s.agent, s.kind, s.profile_id, COALESCE(r.state, 'launching'), COALESCE(r.state_since, s.created_at),
    COALESCE(r.state_updated_at, s.created_at), COALESCE(r.last_seen, s.created_at), r.last_model_request_at, COALESCE(r.live, 0), l.steps, x.exited_at, x.exit_code, x.exit_signal
    FROM sessions s LEFT JOIN session_runtime r ON r.session_id = s.id LEFT JOIN session_launches l ON l.session_id = s.id LEFT JOIN session_exit_screens x ON x.session_id = s.id";

fn scan_session(row: &Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get(0)?,
        label: row.get(1)?,
        directory: row.get(2)?,
        agent: row.get(3)?,
        kind: row.get(4)?,
        profile_id: row.get(5)?,
        state: row.get(6)?,
        state_since: row.get(7)?,
        state_updated_at: row.get(8)?,
        last_seen: row.get(9)?,
        last_model_request_at: row.get(10)?,
        live: row.get(11)?,
        launch: row
            .get::<_, Option<String>>(12)?
            .and_then(|steps| serde_json::from_str(&steps).ok()),
        exit: match row.get::<_, Option<String>>(13)? {
            Some(at) => Some(TerminalExit {
                at,
                code: row.get(14)?,
                signal: row.get(15)?,
            }),
            None => None,
        },
    })
}

fn tombstoned(tx: &Transaction, id: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)",
        [id],
        |row| row.get(0),
    )?)
}

fn write_state(tx: &Transaction, id: &str, state: &str, live: bool, at: &str) -> Result<bool> {
    let rows = tx.execute(
        "INSERT INTO session_runtime (session_id, state, state_since, state_updated_at, last_seen, last_model_request_at, agent, live)
         SELECT ?1, ?2, ?3, ?3, ?3, ?3, agent, ?4 FROM sessions WHERE id = ?1 AND closed_at = ''
         ON CONFLICT (session_id) DO UPDATE SET
            state_since = CASE WHEN session_runtime.state = excluded.state THEN session_runtime.state_since ELSE excluded.state_since END,
            state_updated_at = CASE WHEN session_runtime.state = excluded.state THEN session_runtime.state_updated_at ELSE excluded.state_updated_at END,
            state = excluded.state, live = excluded.live",
        params![id, state, at, live],
    )?;
    Ok(rows > 0)
}

impl Store {
    pub async fn add_with_launch(&self, session: Session, steps: Vec<LaunchStep>) -> Result<()> {
        let host = self.machine_id.clone();
        self.home
            .write(move |tx| {
                if tombstoned(tx, &session.id)? {
                    return Err(StoreError::Refused(format!("session {} is closing", session.id)));
                }
                let known: Option<String> = tx.query_row("SELECT closed_at FROM sessions WHERE id = ?", [&session.id], |row| row.get(0)).optional()?;
                match known.as_deref() {
                    Some("") => return Err(StoreError::Refused(format!("session {} already exists", session.id))),
                    Some(_) => return Err(StoreError::Refused(format!("add session {}: session is closed", session.id))),
                    None => {}
                }
                let at = golang::rfc3339_nano(now());
                tx.execute(
                    "INSERT INTO sessions (id, user_label, agent, kind, directory, profile_id, created_at, host, launch_intent) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![session.id, session.label, session.agent, session.kind, session.directory, session.profile_id, at, host, json!({"approval_route": "user", "asks": true}).to_string()],
                )?;
                let request = json!({"id": session.id, "cwd": session.directory, "agent": session.agent}).to_string();
                tx.execute("INSERT INTO session_launches (session_id, request, steps, created_at, updated_at) VALUES (?, ?, ?, ?, ?)", params![session.id, request, serde_json::to_string(&steps).unwrap_or_default(), at, at])?;
                Ok(())
            })
            .await
    }

    pub async fn set_launch_step(
        &self,
        id: &str,
        step: LaunchStep,
        facts: Vec<Event>,
    ) -> Result<()> {
        let id = id.to_string();
        self.home
            .write(move |tx| {
                let changed = tx.execute(
                    "UPDATE session_launches SET steps = ?, updated_at = ? WHERE session_id = ?",
                    params![
                        serde_json::to_string(&[step]).unwrap_or_default(),
                        golang::rfc3339_nano(now()),
                        id
                    ],
                )?;
                if changed == 0 {
                    return Err(StoreError::NotFound(format!(
                        "read the launch of session {id}: no launch"
                    )));
                }
                append_facts(tx, &facts)?;
                Ok(())
            })
            .await
    }

    pub async fn remove_session_launch(&self, id: &str, facts: Vec<Event>) -> Result<bool> {
        let id = id.to_string();
        self.home
            .write(move |tx| {
                let removed =
                    tx.execute("DELETE FROM session_launches WHERE session_id = ?", [&id])? > 0;
                if removed {
                    append_facts(tx, &facts)?;
                }
                Ok(removed)
            })
            .await
    }

    pub async fn mark_launched(&self, id: &str, use_directory: bool) -> Result<()> {
        let (id, host) = (id.to_string(), self.machine_id.clone());
        self.home
            .write(move |tx| {
                let at = now();
                tx.execute("UPDATE sessions SET launched_at = ? WHERE id = ? AND closed_at = ''", params![golang::rfc3339_nano(at), id])?;
                if use_directory {
                    tx.execute(
                        "INSERT INTO recent_locations (profile_id, host, path, last_seen, use_count) SELECT profile_id, ?1, directory, ?2, 1 FROM sessions WHERE id = ?3
                         ON CONFLICT(profile_id, host, path) DO UPDATE SET last_seen = excluded.last_seen, use_count = use_count + 1",
                        params![host, golang::rfc3339(at), id],
                    )?;
                }
                Ok(())
            })
            .await
    }

    /// The change and the facts that announce it commit together. False when the session is closed or unknown.
    pub async fn save_session_runtime(
        &self,
        id: &str,
        state: &str,
        live: bool,
        screen: Option<ExitScreen>,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (id, state) = (id.to_string(), state.to_string());
        self.home
            .write(move |tx| {
                if !write_state(tx, &id, &state, live, &golang::rfc3339_nano(now()))? {
                    return Ok(false);
                }
                if let Some(screen) = screen {
                    tx.execute(
                        "INSERT INTO session_exit_screens (session_id, text, cols, rows, exit_code, exit_signal, exited_at) VALUES (?, ?, ?, ?, ?, ?, ?)
                         ON CONFLICT(session_id) DO UPDATE SET text = excluded.text, cols = excluded.cols, rows = excluded.rows, exit_code = excluded.exit_code, exit_signal = excluded.exit_signal, exited_at = excluded.exited_at",
                        params![id, screen.text, screen.cols, screen.rows, screen.exit_code, screen.exit_signal, screen.exited_at],
                    )?;
                }
                append_facts(tx, &facts)?;
                Ok(true)
            })
            .await
    }

    pub async fn session_exit_screen(&self, id: &str) -> Result<Option<ExitScreen>> {
        let id = id.to_string();
        self.home
            .read(move |tx| {
                Ok(tx
                    .query_row("SELECT text, cols, rows, exit_code, exit_signal, exited_at FROM session_exit_screens WHERE session_id = ?", [id], |row| {
                        Ok(ExitScreen { text: row.get(0)?, cols: row.get(1)?, rows: row.get(2)?, exit_code: row.get(3)?, exit_signal: row.get(4)?, exited_at: row.get(5)? })
                    })
                    .optional()?)
            })
            .await
    }

    pub async fn get(&self, id: &str) -> Result<Option<Session>> {
        let id = id.to_string();
        self.home
            .read(move |tx| {
                Ok(tx
                    .prepare_cached(&format!(
                        "SELECT {SESSION_COLUMNS} WHERE s.id = ? AND s.closed_at = ''"
                    ))?
                    .query_row([id], scan_session)
                    .optional()?)
            })
            .await
    }

    /// Every session a person can name, open or closed, in the given profile or in all.
    pub async fn sessions_named(&self, profile_id: &str) -> Result<Vec<SessionProfile>> {
        let profile_id = profile_id.to_string();
        self.home
            .read(move |tx| {
                let mut rows = tx.prepare_cached("SELECT id, profile_id, closed_at = '' FROM sessions WHERE (closed_at = '' OR command_terminal = 0) AND (?1 = '' OR profile_id = ?1)")?;
                let known = rows
                    .query_map([profile_id], |row| {
                        Ok(SessionProfile {
                            id: row.get(0)?,
                            profile_id: row.get(1)?,
                            open: row.get(2)?,
                        })
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(known)
            })
            .await
    }

    pub async fn session_profile_id(&self, id: &str) -> Result<Option<String>> {
        let id = id.to_string();
        self.home
            .read(move |tx| {
                Ok(tx
                    .query_row(
                        "SELECT profile_id FROM sessions WHERE id = ?",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
    }

    pub async fn record_session_focus(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.home
            .write(move |tx| {
                tx.execute("INSERT INTO session_focus(session_id, focused_at) VALUES(?, ?) ON CONFLICT(session_id) DO UPDATE SET focused_at = excluded.focused_at", params![id, golang::rfc3339_nano(now())])?;
                Ok(())
            })
            .await
    }

    pub async fn desktop_profile_id(&self, id: &str) -> Result<Option<String>> {
        let id = id.to_string();
        self.home
            .read(move |tx| {
                Ok(tx
                    .query_row(
                        "SELECT profile_id FROM desktops WHERE id = ?",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
    }

    pub async fn list(&self) -> Result<Vec<Session>> {
        self.home
            .read(|tx| {
                let mut rows = tx.prepare_cached(&format!(
                    "SELECT {SESSION_COLUMNS} WHERE s.closed_at = '' ORDER BY s.created_at, s.id"
                ))?;
                let sessions = rows
                    .query_map([], scan_session)?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(sessions)
            })
            .await
    }

    pub async fn prepare_session_teardown(
        &self,
        id: &str,
        terminal_id: Option<String>,
    ) -> Result<()> {
        let id = id.to_string();
        self.home
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO session_teardown_tombstones (session_id, requested_at, driver_terminal_id) VALUES (?, ?, ?)
                     ON CONFLICT(session_id) DO UPDATE SET requested_at = excluded.requested_at,
                        driver_terminal_id = CASE WHEN session_teardown_tombstones.driver_terminal_id = '' THEN excluded.driver_terminal_id ELSE session_teardown_tombstones.driver_terminal_id END",
                    params![id, golang::rfc3339_nano(now()), terminal_id.unwrap_or_default()],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn session_teardowns(&self) -> Result<Vec<(String, String)>> {
        self.home
            .read(|tx| {
                let mut rows = tx.prepare(
                    "SELECT session_id, driver_terminal_id FROM session_teardown_tombstones",
                )?;
                let found = rows
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(found)
            })
            .await
    }

    pub async fn clear_session_teardown(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.home
            .write(move |tx| {
                tx.execute(
                    "DELETE FROM session_teardown_tombstones WHERE session_id = ?",
                    [id],
                )?;
                Ok(())
            })
            .await
    }

    /// Closes the session even when its panes cannot leave their desktop, and answers why they could not.
    pub async fn close_session(
        &self,
        id: &str,
        closed: SessionClose,
        facts: impl FnOnce(&Value) -> Vec<Event> + Send + 'static,
    ) -> Result<Option<StoreError>> {
        let id = id.to_string();
        self.profiles_tx(move |tx, _| {
            let at = now();
            let affected = tx.execute(
                "UPDATE sessions SET closed_at = ?, closed_by = ?, close_reason = ?, user_label = CASE WHEN agent = 'shell' AND user_label = '' THEN ? ELSE user_label END WHERE id = ? AND closed_at = ''",
                params![golang::rfc3339_nano(at), closed.by, closed.reason, closed.fallback_label, id],
            )?;
            if affected != 1 {
                return Ok(None);
            }
            tx.execute_batch("SAVEPOINT placement")?;
            let still_placed = remove_session_placement(tx, &golang::sortable(at), &id).err();
            if still_placed.is_some() {
                tx.execute_batch("ROLLBACK TO placement")?;
            }
            tx.execute_batch("RELEASE placement")?;
            tx.execute("UPDATE session_runtime SET live = 0 WHERE session_id = ?", [&id])?;
            tx.execute("DELETE FROM terminal_bindings WHERE session_id = ?", [&id])?;
            let entry = tx.query_row(
                "SELECT s.id, s.user_label, s.directory, s.agent, s.kind, s.profile_id, p.name, s.closed_at, s.closed_by, s.close_reason, COALESCE(r.state, 'launching'), COALESCE(r.last_seen, s.created_at)
                 FROM sessions s LEFT JOIN session_runtime r ON r.session_id = s.id LEFT JOIN profiles p ON p.id = s.profile_id WHERE s.id = ?",
                [&id],
                |row| {
                    let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
                    let closed_by = text(8)?;
                    let mut entry = json!({"id": text(0)?, "label": text(1)?, "directory": text(2)?, "agent": text(3)?, "kind": text(4)?, "profile_id": text(5)?, "profile_name": text(6)?,
                        "closed_at": text(7)?, "closed_by": closed_by.strip_prefix("session:").unwrap_or(&closed_by), "state": text(10)?, "last_seen": text(11)?});
                    let reason = text(9)?;
                    if !reason.is_empty() {
                        entry["close_reason"] = json!(reason);
                    }
                    Ok(entry)
                },
            )?;
            append_facts(tx, &facts(&entry))?;
            Ok(still_placed)
        })
        .await
    }

    pub async fn discard_spawn_session(&self, id: &str, facts: Vec<Event>) -> Result<()> {
        let id = id.to_string();
        self.profiles_tx(move |tx, at| {
            remove_session_placement(tx, at, &id)?;
            for table in ["session_launches", "session_runtime", "terminal_bindings"] {
                tx.execute(&format!("DELETE FROM {table} WHERE session_id = ?"), [&id])?;
            }
            tx.execute("DELETE FROM sessions WHERE id = ?", [&id])?;
            append_facts(tx, &facts)?;
            Ok(())
        })
        .await
    }
}
