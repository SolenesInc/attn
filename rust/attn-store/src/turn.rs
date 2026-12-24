use std::collections::HashMap;
use std::time::SystemTime;

use attn_harness::attention;
use attn_protocol::{Session, SessionID};
use attn_rt::golang;
use rusqlite::{Connection, Row, ToSql, params};

use crate::error::Kind;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;
use crate::timestamps::{parse_store_time, turn_stamp};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnStamps {
    pub opened_at: Option<SystemTime>,
    pub settled_at: Option<SystemTime>,
    pub snoozed_until: Option<SystemTime>,
    pub agent_at: Option<SystemTime>,
    pub requested_at: Option<SystemTime>,
    pub capture_at: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnOpening {
    pub opens: bool,
    pub breaks_snooze: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnOpeningOutcome {
    pub held_by_snooze: bool,
    pub ended_snooze: Option<SystemTime>,
}

fn stamp(row: &Row, column: usize) -> rusqlite::Result<Option<SystemTime>> {
    Ok(parse_store_time(&row.get::<_, String>(column)?))
}

/// Marks the turns as settled that the sessions still owe. `sessions` is a query for their ids, whose parameters are
/// numbered from ?1.
pub(crate) fn settle_owed_turns(
    tx: &Connection,
    at: &str,
    sessions: &str,
    params: &[&dyn ToSql],
) -> rusqlite::Result<()> {
    let at_index = params.len() + 1;
    let mut all = params.to_vec();
    all.push(&at);
    tx.exec(
        &format!(
            "UPDATE session_runtime SET turn_settled_at = MAX(?{at_index}, turn_opened_at)
		WHERE turn_opened_at > turn_settled_at AND session_id IN ({sessions})"
        ),
        all.as_slice(),
    )
    .map(drop)
}

/// What the wire tells of a session's turn: an open one, a snooze, and whether an agent opened it.
pub fn apply_turn_stamps(session: &mut Session, stamps: &TurnStamps) {
    session.turn_opened_at = stamps
        .opened_at
        .filter(|_| stamps.opened_at > stamps.settled_at)
        .map(golang::rfc3339_nano);
    session.turn_snoozed_until = stamps.snoozed_until.map(golang::rfc3339_nano);
    let by_agent = attention::turn_by_agent(stamps.opened_at, stamps.settled_at, stamps.agent_at);
    session.turn_by_agent = by_agent.then_some(true);
}

impl Files<'_> {
    pub(crate) fn wire_host(&self, machine: String) -> String {
        match machine == self.store.machine_id {
            true => String::new(),
            false => machine,
        }
    }

    pub(crate) fn turn_stamps(&self, id: &str) -> TurnStamps {
        let stamps = |row: &Row| {
            Ok(TurnStamps {
                opened_at: stamp(row, 0)?,
                settled_at: stamp(row, 1)?,
                snoozed_until: stamp(row, 2)?,
                agent_at: stamp(row, 3)?,
                requested_at: stamp(row, 4)?,
                capture_at: stamp(row, 5)?,
            })
        };
        let read = self.of_runtime(id).0.one(
            "SELECT turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, turn_requested_at, turn_capture_at FROM session_runtime WHERE session_id = ?",
            [id],
            stamps,
        );
        read.map_err(crate::StoreError::from).unwrap_or_else(|err| {
            if !err.is(Kind::NoRows) {
                let failed = format!("TurnStamps: failed for session {id}: {err}");
                self.store.log(failed);
            }
            TurnStamps::default()
        })
    }
}

impl Store {
    /// The open sessions that are snoozed, and until when.
    pub async fn snoozed_sessions(&self) -> HashMap<SessionID, SystemTime> {
        let read = |files: &Files| {
            let mut snoozed = HashMap::new();
            for conn in files.all() {
                let rows = conn.all(
                    "SELECT id, turn_snoozed_until FROM sessions_with_runtime WHERE turn_snoozed_until != '' AND closed_at = ''",
                    [],
                    |row| Ok((row.get(0)?, stamp(row, 1)?)),
                );
                match rows {
                    Ok(rows) => snoozed.extend(
                        rows.into_iter()
                            .filter_map(|(id, until): (SessionID, _)| Some((id, until?))),
                    ),
                    Err(err) => files.store.log(format!("SnoozedSessions: failed: {err}")),
                }
            }
            Ok(snoozed)
        };
        self.0
            .or_log("SnoozedSessions: failed", self.0.read(read).await)
    }

    pub async fn turn_stamps(&self, id: &str) -> TurnStamps {
        let asked = id.to_string();
        let read = self.0.read(move |files| Ok(files.turn_stamps(&asked)));
        let failed = format!("TurnStamps: failed for session {id}");
        self.0.or_log(failed, read.await)
    }

    /// False for a session that is not open.
    pub async fn set_turn(
        &self,
        id: &str,
        opened_at: Option<SystemTime>,
        settled_at: Option<SystemTime>,
    ) -> bool {
        let failed = format!("SetTurn: session={id}");
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let (conn, mirrored) = files.of_session(&id);
            let changed = conn.exec(
                "INSERT INTO session_runtime (session_id, turn_opened_at, turn_settled_at, agent)
		SELECT ?, ?, ?, agent FROM sessions WHERE id = ? AND closed_at = ''
		ON CONFLICT (session_id) DO UPDATE SET turn_opened_at = excluded.turn_opened_at, turn_settled_at = excluded.turn_settled_at",
                params![id, turn_stamp(opened_at), turn_stamp(settled_at), id],
            )?;
            if changed > 0 && mirrored {
                files.store.mirror.write().mark_runtime(&id);
            }
            Ok(changed > 0)
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }

    pub async fn set_session_priority(&self, id: &str, priority: bool) -> bool {
        let failed = format!("SetSessionPriority: failed for session {id}");
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let query = "UPDATE sessions SET priority = ? WHERE id = ? AND closed_at = ''";
            Ok(files.home().exec(query, params![priority, id])? == 1)
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }
}
