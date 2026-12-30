use std::collections::HashMap;
use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_machine::jobs::NewJob;
use attn_protocol::{SessionID, SessionState};
use attn_rt::bus::Event;
use attn_rt::golang;
use attn_transcript::sessioncost::Checkpoint;
use rusqlite::{Connection, OptionalExtension, params};

use crate::bus;
use crate::error::{Doing, Kind, Result};
use crate::files::{Files, begin};
use crate::job_store::enqueue_in;
use crate::session_exit_screens::{SessionExitScreen, upsert_session_exit_screen};
use crate::session_monitor_cost::{
    CostEntry, ON_RUNTIME_COST_CONFLICT, UPSERT_RUNTIME_COST, encoded,
};
use crate::sql::Sql;
use crate::store::Store;
use crate::store_sessions::{AgentDriverReportCursor, stored_seq};
use crate::timestamps::{parse_store_time, turn_stamp};
use crate::turn::TurnStamps;

/// What the monitor knows of a session, as it is saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionRuntimeState {
    pub live: bool,
    pub state: SessionState,
    pub since: Option<SystemTime>,
    pub updated: Option<SystemTime>,
    pub turn: TurnStamps,
    pub last_model_request_at: Option<SystemTime>,
    pub driver: AgentDriverReportCursor,
    pub driver_metadata: String,
    pub driver_transcript: String,
    pub branch: BranchInfo,
    pub harness_title: String,
    pub last_seen: Option<SystemTime>,
    pub pull_requests: String,
    pub conversation_native_id: String,
    pub conversation_transcript_path: String,
    pub server_completion: i64,
    pub background: String,
    pub notification_stop: bool,
    pub judged_through: Option<SystemTime>,
    pub failure: String,
    pub pick_failure: String,
}

#[derive(Debug, Clone, Default)]
pub struct SessionCostWrite {
    pub checkpoint: Checkpoint,
    pub durable: bool,
}

#[derive(Debug, Clone)]
pub struct SessionExitWrite {
    /// The session of an empty id is the one that the bundle is for.
    pub screen: SessionExitScreen,
    pub at: SystemTime,
}

/// What is saved of one session at once. What is None stays as it is.
#[derive(Debug, Clone, Default)]
pub struct SessionRuntimeBundle {
    pub runtime: Option<SessionRuntimeState>,
    pub cost: Option<SessionCostWrite>,
    pub exit_screen: Option<SessionExitWrite>,
    pub file_reports: Option<String>,
    /// The job that must follow the exit. It is saved with it.
    pub after_exit: Option<NewJob>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionRuntimeRecords {
    pub live: bool,
    pub agent: String,
    pub pending_conversations: String,
    pub pull_requests: String,
    pub file_reports: String,
    /// The home that the records are copied from, or "" for the home's own.
    pub home_id: String,
    pub conversation_native_id: String,
    pub conversation_transcript_path: String,
    pub server_completion: i64,
    pub background: String,
    pub notification_stop: bool,
    pub judged_through: Option<SystemTime>,
    pub failure: String,
    pub pick_failure: String,
}

const UPSERT_SESSION_RUNTIME: &str = "INSERT INTO session_runtime (session_id, state, state_since, state_updated_at,
	turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, turn_requested_at, turn_capture_at, last_model_request_at,
	agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_metadata, agent_driver_transcript_path, agent_driver_route,
	branch, is_worktree, main_repo, repository, repository_origin, harness_title, last_seen, pull_requests, conversation_native_id, conversation_transcript_path, agent, live, server_completion, background, notification_stop, judged_through, failure, pick_failure)
	SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULLIF(?, ''), ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, agent, ?, ?, ?, ?, ?, ?, ?
	FROM sessions
	WHERE id = ? AND closed_at = ''
	ON CONFLICT (session_id) DO UPDATE SET state = excluded.state, state_since = excluded.state_since, state_updated_at = excluded.state_updated_at,
	turn_opened_at = excluded.turn_opened_at, turn_settled_at = excluded.turn_settled_at, turn_snoozed_until = excluded.turn_snoozed_until,
	turn_agent_at = excluded.turn_agent_at, turn_requested_at = excluded.turn_requested_at, turn_capture_at = excluded.turn_capture_at, last_model_request_at = excluded.last_model_request_at,
	agent_driver_plugin_name = excluded.agent_driver_plugin_name, agent_driver_run_id = excluded.agent_driver_run_id,
	agent_driver_report_seq = excluded.agent_driver_report_seq, agent_metadata = excluded.agent_metadata, agent_driver_route = excluded.agent_driver_route,
	agent_driver_transcript_path = excluded.agent_driver_transcript_path, branch = excluded.branch, is_worktree = excluded.is_worktree,
	main_repo = excluded.main_repo, repository = excluded.repository, repository_origin = excluded.repository_origin, harness_title = excluded.harness_title,
	last_seen = CASE WHEN excluded.last_seen = '' THEN session_runtime.last_seen ELSE excluded.last_seen END,
	pull_requests = excluded.pull_requests, agent = excluded.agent, live = excluded.live,
	conversation_native_id = excluded.conversation_native_id, conversation_transcript_path = excluded.conversation_transcript_path,
	server_completion = excluded.server_completion, background = excluded.background, notification_stop = excluded.notification_stop,
	judged_through = excluded.judged_through, failure = excluded.failure, pick_failure = excluded.pick_failure";

fn stamp(at: Option<SystemTime>) -> String {
    at.map(golang::rfc3339_nano).unwrap_or_default()
}

fn upsert_runtime(tx: &Connection, id: &str, state: &SessionRuntimeState) -> Result<usize> {
    let (turn, driver, branch) = (&state.turn, &state.driver, &state.branch);
    Ok(tx.exec(
        UPSERT_SESSION_RUNTIME,
        params![
            id,
            state.state,
            stamp(state.since),
            stamp(state.updated),
            turn_stamp(turn.opened_at),
            turn_stamp(turn.settled_at),
            turn_stamp(turn.snoozed_until),
            turn_stamp(turn.agent_at),
            turn_stamp(turn.requested_at),
            turn_stamp(turn.capture_at),
            stamp(state.last_model_request_at),
            driver.plugin_name,
            driver.run_id,
            stored_seq(driver.seq, 14)?,
            state.driver_metadata,
            state.driver_transcript,
            driver.route,
            branch.branch,
            branch.is_worktree,
            branch.main_repo,
            branch.repository,
            branch.origin,
            state.harness_title,
            stamp(state.last_seen),
            state.pull_requests,
            state.conversation_native_id,
            state.conversation_transcript_path,
            state.live,
            state.server_completion,
            state.background,
            state.notification_stop,
            turn_stamp(state.judged_through),
            state.failure,
            state.pick_failure,
            id,
        ],
    )?)
}

/// The rows of a bundle that are in the file of the session, home.db or mirror.db.
struct RuntimeRows<'a> {
    runtime: Option<&'a SessionRuntimeState>,
    file_reports: Option<&'a str>,
    cost: Option<&'a str>,
}

impl RuntimeRows<'_> {
    fn is_empty(&self) -> bool {
        self.runtime.is_none() && self.file_reports.is_none() && self.cost.is_none()
    }

    /// Whether anything was written, or None when the session is not open and so its runtime was not.
    fn write(&self, tx: &Connection, id: &str) -> Result<Option<bool>> {
        let mut written = 0;
        if let Some(state) = self.runtime {
            written = upsert_runtime(tx, id, state).doing(|| "runtime")?;
            if written == 0 {
                return Ok(None);
            }
        }
        if let Some(reports) = self.file_reports {
            written += tx
                .exec(
                    "INSERT INTO session_runtime (session_id, file_reports)
	SELECT ?, ?
	FROM sessions
	WHERE id = ? AND closed_at = ''
	ON CONFLICT (session_id) DO UPDATE SET file_reports = excluded.file_reports",
                    [id, reports, id],
                )
                .doing(|| "file reports")?;
        }
        if let Some(cost) = self.cost {
            let query =
                format!("{UPSERT_RUNTIME_COST} AND closed_at = ''{ON_RUNTIME_COST_CONFLICT}");
            written += tx.exec(&query, [id, cost, id]).doing(|| "cost")?;
        }
        Ok(Some(written > 0))
    }
}

/// The rows of a bundle that are always in home.db.
struct HomeRows<'a> {
    exit: Option<&'a SessionExitWrite>,
    after_exit: Option<&'a NewJob>,
    job_due: SystemTime,
    facts: &'a [Event],
    now: SystemTime,
}

impl HomeRows<'_> {
    fn is_empty(&self) -> bool {
        self.exit.is_none() && self.facts.is_empty()
    }

    fn write(&self, tx: &Connection) -> Result<Vec<i64>> {
        if let Some(exit) = self.exit {
            upsert_session_exit_screen(tx, &exit.screen, exit.at).doing(|| "exit screen")?;
            if let Some(job) = self.after_exit {
                enqueue_in(tx, job.clone(), self.job_due).doing(|| "job after the exit")?;
            }
        }
        bus::append(tx, self.facts, self.now).doing(|| "facts")
    }
}

impl Files<'_> {
    /// The cost as memory will have it, and as its row will when it is time to save. None for a session that is not open.
    fn next_cost(
        &self,
        id: &str,
        write: SessionCostWrite,
        now: SystemTime,
    ) -> Result<Option<(CostEntry, Option<String>)>> {
        let (last, live) = match self.live_session_cost(id) {
            Err(err) if err.is(Kind::NoRows) => return Ok(None),
            read => read.doing(|| "cost")?,
        };
        if !live {
            return Ok(None);
        }
        let saves = write.durable || !last.saved_lately(now);
        let row = saves.then(|| encoded(id, &write.checkpoint)).transpose()?;
        let next = CostEntry {
            state: write.checkpoint,
            unsaved: !saves,
            saved_at: if saves { Some(now) } else { last.saved_at },
        };
        Ok(Some((next, row)))
    }

    /// Whether anything was written, and the seqs of the facts. None when the session is not open.
    fn write_bundle(
        &self,
        id: &str,
        rows: &RuntimeRows,
        home_rows: &HomeRows,
    ) -> Result<Option<(bool, Vec<i64>)>> {
        let exits = home_rows.exit.is_some();
        let (conn, mirrored) = self.of_session(id);
        if !mirrored {
            let tx = self.begin().doing(|| "begin session runtime bundle")?;
            let Some(written) = rows.write(&tx, id)? else {
                return Ok(None);
            };
            let seqs = home_rows.write(&tx)?;
            tx.commit().doing(|| "commit session runtime bundle")?;
            return Ok(Some((written || exits, seqs)));
        }
        let mut written = false;
        if !rows.is_empty() {
            let tx = begin(conn).doing(|| "begin mirrored session runtime bundle")?;
            let Some(changed) = rows.write(&tx, id)? else {
                return Ok(None);
            };
            tx.commit()
                .doing(|| "commit mirrored session runtime bundle")?;
            if changed {
                self.store.mirror.write().mark_runtime(id);
            }
            written = changed;
        }
        let mut seqs = Vec::new();
        if !home_rows.is_empty() {
            let tx = self.begin().doing(|| "begin session runtime home side")?;
            seqs = home_rows.write(&tx)?;
            tx.commit().doing(|| "commit session runtime home side")?;
        }
        Ok(Some((written || exits, seqs)))
    }
}

impl Store {
    /// Whether anything was written, and the seqs of the facts, which go only with the runtime.
    ///
    /// `on_commit` gets the seqs too. It runs under the store's lock on the writer's thread, which is no thread of the
    /// runtime, so it may only touch memory. It does not run when the bundle fails, or has a runtime for a session that is
    /// not open.
    pub async fn save_session_runtime_bundle(
        &self,
        id: &str,
        bundle: SessionRuntimeBundle,
        facts: Vec<Event>,
        now: SystemTime,
        on_commit: impl FnOnce(&[i64]) + Send + 'static,
    ) -> Result<(bool, Vec<i64>)> {
        let id = id.to_string();
        let save = move |files: &mut Files| {
            let next_cost = match bundle.cost {
                Some(cost) => files.next_cost(&id, cost, now)?,
                None => None,
            };
            let rows = RuntimeRows {
                runtime: bundle.runtime.as_ref(),
                file_reports: bundle.file_reports.as_deref(),
                cost: next_cost.as_ref().and_then(|(_, row)| row.as_deref()),
            };
            let exit = bundle.exit_screen.map(|mut exit| {
                if exit.screen.session_id.is_empty() {
                    exit.screen.session_id.clone_from(&id);
                }
                exit
            });
            let home_rows = HomeRows {
                exit: exit.as_ref(),
                after_exit: bundle.after_exit.as_ref(),
                job_due: files.store.clock.now(),
                facts: if rows.runtime.is_some() { &facts } else { &[] },
                now,
            };
            let mut saved = (false, Vec::new());
            if !rows.is_empty() || !home_rows.is_empty() {
                match files.write_bundle(&id, &rows, &home_rows)? {
                    Some(written) => saved = written,
                    None => return Ok(saved),
                }
            }
            if let Some((entry, _)) = next_cost {
                files.store.live_costs.lock().insert(id, entry);
            }
            on_commit(&saved.1);
            Ok(saved)
        };
        self.0.locked(save).await
    }

    pub async fn mark_session_recoverable(&self, id: &str, at: SystemTime) -> Result<()> {
        let id = id.to_string();
        let mark = move |files: &mut Files| {
            let stamp = golang::rfc3339_nano(at);
            files.home().exec(
                "INSERT INTO session_runtime (session_id, state, state_since, state_updated_at, live)
		VALUES (?, ?, ?, ?, 0)
		ON CONFLICT(session_id) DO UPDATE SET
			state = excluded.state,
			state_since = excluded.state_since,
			state_updated_at = excluded.state_updated_at,
			live = 0",
                [&*id, "recoverable", &stamp, &stamp],
            )?;
            Ok(())
        };
        self.0.locked(mark).await
    }

    pub async fn session_runtime_records(&self, id: &str) -> SessionRuntimeRecords {
        let failed = format!("session {id} runtime records");
        let id = id.to_string();
        let read = move |files: &Files| {
            let (conn, mirrored) = files.of_runtime(&id);
            let records = conn.one(
                "SELECT pending_conversations, pull_requests, file_reports, agent, live, conversation_native_id, conversation_transcript_path, server_completion, background, notification_stop, judged_through, failure, pick_failure FROM session_runtime WHERE session_id = ?",
                [&id],
                |row| {
                    Ok(SessionRuntimeRecords {
                        pending_conversations: row.get(0)?,
                        pull_requests: row.get(1)?,
                        file_reports: row.get(2)?,
                        agent: row.get(3)?,
                        live: row.get(4)?,
                        conversation_native_id: row.get(5)?,
                        conversation_transcript_path: row.get(6)?,
                        server_completion: row.get(7)?,
                        background: row.get(8)?,
                        notification_stop: row.get(9)?,
                        judged_through: parse_store_time(&row.get::<String>(10)?),
                        failure: row.get(11)?,
                        pick_failure: row.get(12)?,
                        home_id: match mirrored {
                            true => files.store.mirror.read().home_id.clone(),
                            false => String::new(),
                        },
                    })
                },
            );
            Ok(records.optional()?.unwrap_or_default())
        };
        self.0.or_log(failed, self.0.read(read).await)
    }

    pub async fn has_session_runtime(&self, id: &str) -> bool {
        let failed = format!("session {id} runtime existence");
        let id = id.to_string();
        let read = move |files: &Files| {
            let query = "SELECT EXISTS(SELECT 1 FROM session_runtime WHERE session_id = ?)";
            Ok(files.of_runtime(&id).0.value(query, [&id])?)
        };
        self.0.or_log(failed, self.0.read(read).await)
    }

    /// Those of the home are saved before those of copies, which are another file's.
    pub async fn save_session_pending_conversations(
        &self,
        pending: HashMap<SessionID, String>,
    ) -> Result<()> {
        let save = move |files: &mut Files| {
            let (copies, own): (Vec<_>, Vec<_>) =
                pending.iter().partition(|(id, _)| files.of_runtime(id).1);
            let write = |conn: &Connection, items: &[(&SessionID, &String)]| -> Result<()> {
                if items.is_empty() {
                    return Ok(());
                }
                let tx = begin(conn)?;
                for (id, chain) in items {
                    tx.exec(
                        "INSERT INTO session_runtime(session_id, pending_conversations) VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET pending_conversations = excluded.pending_conversations",
                        [id, chain],
                    )?;
                }
                Ok(tx.commit()?)
            };
            write(files.home(), &own)?;
            if let Some(mirror) = files.mirror_file() {
                write(mirror, &copies)?;
            }
            let mut state = files.store.mirror.write();
            for (id, _) in copies {
                state.mark_runtime(id);
            }
            Ok(())
        };
        self.0.locked(save).await
    }

    pub async fn pending_session_conversations(&self) -> HashMap<SessionID, String> {
        let read = |files: &Files| {
            let mut pending = HashMap::new();
            for conn in files.all() {
                pending.extend(files.readable_or_log(
                    conn,
                    "pending conversations",
                    "SELECT session_id, pending_conversations FROM session_runtime WHERE pending_conversations != ''",
                    |row| Ok((row.get(0)?, row.get(1)?)),
                ));
            }
            Ok(pending)
        };
        self.0
            .or_log("pending conversations", self.0.read(read).await)
    }
}
