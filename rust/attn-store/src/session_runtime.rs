use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::runtime::{
    Background, BranchInfo, ConversationObservation, Exit, PullRequest, RunRecordExtra,
    RuntimeCore, RuntimeRecord, SavedFileReports, TurnStamps, decode_standing_verdict,
    decode_stored_json,
};
use attn_machine::jobs::NewJob;
use attn_protocol::{SavedPath, SessionID};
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
    CostEntry, ON_RUNTIME_COST_CONFLICT, UPSERT_RUNTIME_COST, decode_session_monitor_cost, encoded,
};
use crate::session_pull_requests::{SessionPullRequestRecord, insert as insert_pull_request};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::store_sessions::stored_seq;
use crate::timestamps::{parse_store_time, turn_stamp};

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

#[derive(Debug, Clone)]
pub struct SessionPullRequestWrite {
    pub record: SessionPullRequestRecord,
    pub fact: Event,
}

/// What is saved of one session at once. What is None stays as it is.
#[derive(Debug, Clone, Default)]
pub struct SessionRuntimeBundle {
    pub runtime: Option<RuntimeRecord>,
    pub cost: Option<SessionCostWrite>,
    pub exit_screen: Option<SessionExitWrite>,
    pub file_reports: Option<String>,
    pub pull_requests: Vec<SessionPullRequestWrite>,
    /// The job that must follow the exit. It is saved with it.
    pub after_exit: Option<NewJob>,
}

/// The outcome of saving a session's runtime bundle.
#[derive(Debug, Clone, Default)]
pub struct SavedRuntimeBundle {
    /// False when the session is no longer open, so nothing was written and `on_commit` did not run.
    pub found: bool,
    pub saved: bool,
    pub seqs: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct LoadedRuntime {
    pub session_known: bool,
    pub runtime_known: bool,
    pub home_id: String,
    pub agent: String,
    pub profile_id: String,
    pub directory: SavedPath,
    pub kind: String,
    pub session_lifetime: String,
    pub started_at: Option<SystemTime>,
    pub bound_conversation: ConversationObservation,
    pub pending_conversations: String,
    pub record: RuntimeRecord,
    pub cost: Checkpoint,
}

const UPSERT_SESSION_RUNTIME: &str = "INSERT INTO session_runtime (session_id, state, state_since, state_updated_at,
	turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, turn_requested_at, turn_capture_at, last_model_request_at,
	agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_metadata, agent_driver_transcript_path, agent_driver_route,
	branch, is_worktree, main_repo, repository, repository_origin, harness_title, last_seen, pull_requests, conversation_native_id, conversation_transcript_path, agent, live, background, notification_stop, judged_through, standing_verdict, failure, pick_failure)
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
	background = excluded.background, notification_stop = excluded.notification_stop,
	judged_through = excluded.judged_through, standing_verdict = excluded.standing_verdict,
	failure = excluded.failure, pick_failure = excluded.pick_failure";

const LOAD_RUNTIME: &str = "SELECT
	(s.id IS NOT NULL), (r.session_id IS NOT NULL),
	COALESCE(s.agent, ''), COALESCE(s.profile_id, ''), COALESCE(s.directory, ''),
	COALESCE(s.kind, ''), COALESCE(s.lifetime, ''), COALESCE(s.launched_at, ''),
	COALESCE(s.resume_session_id, ''), COALESCE(s.transcript_path, ''),
	COALESCE(r.agent, ''), COALESCE(r.live, 0),
	COALESCE(r.state, 'launching'), COALESCE(r.state_since, s.created_at, ''), COALESCE(r.state_updated_at, s.created_at, ''),
	COALESCE(r.last_seen, s.created_at, ''), r.last_model_request_at,
	COALESCE(r.turn_opened_at, ''), COALESCE(r.turn_settled_at, ''), COALESCE(r.turn_snoozed_until, ''),
	COALESCE(r.turn_agent_at, ''), COALESCE(r.turn_requested_at, ''), COALESCE(r.turn_capture_at, ''),
	COALESCE(r.agent_driver_plugin_name, ''), COALESCE(r.agent_driver_run_id, ''), COALESCE(r.agent_driver_report_seq, 0),
	COALESCE(r.agent_driver_route, ''), COALESCE(r.agent_metadata, ''), COALESCE(r.agent_driver_transcript_path, ''),
	COALESCE(r.branch, ''), COALESCE(r.is_worktree, 0), COALESCE(r.main_repo, ''), COALESCE(r.repository, ''), COALESCE(r.repository_origin, ''),
	COALESCE(r.harness_title, ''), COALESCE(r.session_cost_json, ''),
	COALESCE(r.pending_conversations, ''), COALESCE(r.pull_requests, ''), COALESCE(r.file_reports, ''),
	COALESCE(r.conversation_native_id, ''), COALESCE(r.conversation_transcript_path, ''),
	COALESCE(r.background, ''), COALESCE(r.notification_stop, 0), COALESCE(r.judged_through, ''),
	COALESCE(r.failure, ''), COALESCE(r.pick_failure, ''), COALESCE(r.standing_verdict, '')
	FROM (SELECT ?1 AS id) q
	LEFT JOIN sessions s ON s.id = q.id AND s.closed_at = ''
	LEFT JOIN session_runtime r ON r.session_id = q.id
	WHERE s.id IS NOT NULL OR r.session_id IS NOT NULL";

fn stamp(at: Option<SystemTime>) -> String {
    at.map(golang::rfc3339_nano).unwrap_or_default()
}

fn upsert_runtime(tx: &Connection, id: &str, record: &RuntimeRecord) -> Result<usize> {
    let (core, extra) = (&record.core, &record.run_record_extra);
    let (turn, branch) = (&core.turn, &core.branch);
    let pull_requests = record.encode_pull_requests();
    let background = record.encode_background();
    let standing_verdict = record.encode_standing_verdict();
    Ok(tx.exec(
        UPSERT_SESSION_RUNTIME,
        params![
            id,
            core.state.as_str(),
            stamp(core.state_since),
            stamp(core.state_updated),
            turn_stamp(turn.opened_at),
            turn_stamp(turn.settled_at),
            turn_stamp(turn.snoozed_until),
            turn_stamp(turn.agent_at),
            turn_stamp(turn.requested_at),
            turn_stamp(turn.capture_at),
            stamp(core.last_model_request_at),
            extra.owner,
            core.driver_run_id,
            stored_seq(extra.sequence, 14)?,
            extra.note,
            core.driver_path,
            extra.route,
            branch.branch,
            branch.is_worktree,
            branch.main_repo,
            branch.repository,
            branch.origin,
            core.harness_title,
            stamp(core.last_seen),
            pull_requests,
            record.conversation.native_id,
            record.conversation.transcript_path.as_unverified_str(),
            core.live,
            background,
            core.notification_stop,
            turn_stamp(record.judged_through),
            standing_verdict,
            core.failure,
            core.pick_failure,
            id,
        ],
    )?)
}

fn read_loaded_runtime(
    row: &Row,
    id: &str,
    files: &Files<'_>,
    mirrored: bool,
) -> rusqlite::Result<LoadedRuntime> {
    let text = |col| row.get::<String>(col);
    let time = |col| Ok::<_, rusqlite::Error>(parse_store_time(&row.get::<String>(col)?));
    let session_known = row.get::<i64>(0)? != 0;
    let runtime_known = row.get::<i64>(1)? != 0;
    let home_id = match mirrored && runtime_known {
        true => files.store.mirror.read().home_id.clone(),
        false => String::new(),
    };
    let session_agent = text(2)?;
    let runtime_agent = text(10)?;
    let agent = if session_known {
        session_agent
    } else {
        runtime_agent
    };
    let last_model_request_at = row
        .get::<Option<String>>(16)?
        .and_then(|raw| parse_store_time(&raw));
    let seq = u64::try_from(row.get::<i64>(25)?).unwrap_or_default();
    let cost_raw = text(35)?;
    let cached_cost = files
        .store
        .live_costs
        .lock()
        .get(id)
        .map(|entry| entry.state.clone());
    let cost = match cached_cost {
        Some(state) => state,
        None => match decode_session_monitor_cost(&cost_raw) {
            Ok(state) => {
                if session_known {
                    files.store.live_costs.lock().insert(
                        SessionID::new(id),
                        CostEntry {
                            state: state.clone(),
                            ..CostEntry::default()
                        },
                    );
                }
                state
            }
            Err(err) => {
                files
                    .store
                    .log(format!("monitor cost: session={id} load failed: {err}"));
                Checkpoint::default()
            }
        },
    };
    let pull_requests: BTreeMap<String, PullRequest> = decode_stored_json(&text(37)?);
    let file_reports: SavedFileReports = decode_stored_json(&text(38)?);
    let background: Background = decode_stored_json(&text(41)?);
    let core = RuntimeCore {
        live: row.get(11)?,
        state: attn_protocol::SessionState::from_wire(text(12)?),
        state_since: time(13)?,
        state_updated: time(14)?,
        last_seen: time(15)?,
        last_model_request_at,
        turn: TurnStamps {
            opened_at: time(17)?,
            settled_at: time(18)?,
            snoozed_until: time(19)?,
            agent_at: time(20)?,
            requested_at: time(21)?,
            capture_at: time(22)?,
            ..TurnStamps::default()
        },
        driver_run_id: text(24)?.trim().into(),
        driver_path: text(28)?.trim().into(),
        branch: BranchInfo {
            branch: text(29)?,
            is_worktree: row.get(30)?,
            main_repo: text(31)?,
            repository: text(32)?,
            origin: text(33)?,
        },
        harness_title: text(34)?,
        notification_stop: row.get(42)?,
        failure: text(44)?,
        pick_failure: text(45)?,
        ..RuntimeCore::default()
    };
    let record = RuntimeRecord {
        core,
        standing_verdict: decode_standing_verdict(&text(46)?),
        judged_through: time(43)?,
        conversation: ConversationObservation {
            native_id: text(39)?,
            transcript_path: SavedPath::new(text(40)?),
            forked: false,
        },
        run_record_extra: RunRecordExtra {
            owner: text(23)?.trim().into(),
            sequence: seq,
            route: text(26)?,
            note: text(27)?.trim().into(),
        },
        exit: None,
        pull_requests: Arc::new(pull_requests),
        sent_files: file_reports.sent,
        edited_files: file_reports.edited,
        background,
    };
    Ok(LoadedRuntime {
        session_known,
        runtime_known,
        home_id,
        agent,
        profile_id: text(3)?,
        directory: SavedPath::new(text(4)?),
        kind: text(5)?,
        session_lifetime: text(6)?,
        started_at: time(7)?,
        bound_conversation: ConversationObservation {
            native_id: text(8)?.trim().into(),
            transcript_path: SavedPath::new(text(9)?.trim()),
            forked: false,
        },
        pending_conversations: text(36)?,
        record,
        cost,
    })
}

/// The rows of a bundle that are in the file of the session, home.db or mirror.db.
struct RuntimeRows<'a> {
    runtime: Option<&'a RuntimeRecord>,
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
        if let Some(record) = self.runtime {
            written = upsert_runtime(tx, id, record).doing(|| "runtime")?;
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
    pull_requests: &'a [SessionPullRequestWrite],
    job_due: SystemTime,
    facts: &'a [Event],
    now: SystemTime,
}

impl HomeRows<'_> {
    fn is_empty(&self) -> bool {
        self.exit.is_none() && self.pull_requests.is_empty() && self.facts.is_empty()
    }

    fn write(&self, tx: &Connection) -> Result<Vec<i64>> {
        if let Some(exit) = self.exit {
            upsert_session_exit_screen(tx, &exit.screen, exit.at).doing(|| "exit screen")?;
            if let Some(job) = self.after_exit {
                enqueue_in(tx, job.clone(), self.job_due).doing(|| "job after the exit")?;
            }
        }
        let mut seqs = bus::append(tx, self.facts, self.now).doing(|| "facts")?;
        if !self.pull_requests.is_empty() {
            let mut pr_facts = Vec::new();
            for pr in self.pull_requests {
                if insert_pull_request(tx, &pr.record, self.now).doing(|| "pull request")? {
                    pr_facts.push(pr.fact.clone());
                }
            }
            if !pr_facts.is_empty() {
                seqs.extend(bus::append(tx, &pr_facts, self.now).doing(|| "pull request facts")?);
            }
        }
        Ok(seqs)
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
            return Ok(Some((written || exits || !seqs.is_empty(), seqs)));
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
        Ok(Some((written || exits || !seqs.is_empty(), seqs)))
    }

    fn home_exit_screen(&self, id: &str) -> rusqlite::Result<Option<Exit>> {
        self.home()
            .one(
                "SELECT text, cols, rows, exit_code, exit_signal, exited_at FROM session_exit_screens WHERE session_id = ?",
                [id],
                |row| {
                    Ok(Exit {
                        text: row.get(0)?,
                        cols: row.get(1)?,
                        rows: row.get(2)?,
                        code: row.get(3)?,
                        signal: row.get(4)?,
                        at: parse_store_time(&row.get::<String>(5)?),
                        ..Exit::default()
                    })
                },
            )
            .optional()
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
    ) -> Result<SavedRuntimeBundle> {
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
                    exit.screen.session_id = SessionID::new(&id);
                }
                exit
            });
            let home_rows = HomeRows {
                exit: exit.as_ref(),
                after_exit: bundle.after_exit.as_ref(),
                pull_requests: &bundle.pull_requests,
                job_due: files.store.clock.now(),
                facts: if rows.runtime.is_some() { &facts } else { &[] },
                now,
            };
            let mut result = SavedRuntimeBundle {
                found: true,
                ..SavedRuntimeBundle::default()
            };
            if !rows.is_empty() || !home_rows.is_empty() {
                match files.write_bundle(&id, &rows, &home_rows)? {
                    Some((saved, seqs)) => {
                        result.saved = saved;
                        result.seqs = seqs;
                    }
                    None => {
                        return Ok(SavedRuntimeBundle {
                            found: false,
                            ..SavedRuntimeBundle::default()
                        });
                    }
                }
            }
            if let Some((entry, _)) = next_cost {
                files
                    .store
                    .live_costs
                    .lock()
                    .insert(SessionID::new(id), entry);
            }
            on_commit(&result.seqs);
            Ok(result)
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

    pub async fn load_runtime_record(&self, id: &str) -> Option<LoadedRuntime> {
        let failed = format!("load runtime record for session {id}");
        let id = id.to_string();
        let read = move |files: &Files| {
            let (session_conn, session_mirrored) = files.of_session(&id);
            let (runtime_conn, runtime_mirrored) = files.of_runtime(&id);
            let conn = match (session_mirrored, runtime_mirrored) {
                (true, _) => session_conn,
                (false, true) => runtime_conn,
                (false, false) => session_conn,
            };
            let mut loaded = conn
                .one(LOAD_RUNTIME, [&id], |row| {
                    read_loaded_runtime(row, &id, files, runtime_mirrored)
                })
                .optional()?;
            if let Some(loaded) = loaded.as_mut().filter(|loaded| loaded.session_known) {
                loaded.record.exit = files.home_exit_screen(&id)?.map(Arc::new);
            }
            Ok(loaded)
        };
        self.0.or_log(failed, self.0.read(read).await)
    }

    pub async fn session_runtime_home_id(&self, id: &str) -> String {
        if !self.0.mirror.read().has_runtime(id) {
            return String::new();
        }
        let failed = format!("session {id} runtime home");
        let id = id.to_string();
        let read = move |files: &Files| {
            let (conn, mirrored) = files.of_runtime(&id);
            if !mirrored {
                return Ok(String::new());
            }
            let exists: bool = conn.value(
                "SELECT EXISTS(SELECT 1 FROM session_runtime WHERE session_id = ?)",
                [&id],
            )?;
            Ok(match exists {
                true => files.store.mirror.read().home_id.clone(),
                false => String::new(),
            })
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
            let (copies, own): (Vec<_>, Vec<_>) = pending
                .iter()
                .partition(|(id, _)| files.of_runtime(id.as_str()).1);
            let write = |conn: &Connection, items: &[(&SessionID, &String)]| -> Result<()> {
                if items.is_empty() {
                    return Ok(());
                }
                let tx = begin(conn)?;
                for (id, chain) in items {
                    tx.exec(
                        "INSERT INTO session_runtime(session_id, pending_conversations) VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET pending_conversations = excluded.pending_conversations",
                        [id.as_str(), chain.as_str()],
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
                state.mark_runtime(id.as_str());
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
                    |row| Ok((row.scalar(0)?, row.get(1)?)),
                ));
            }
            Ok(pending)
        };
        self.0
            .or_log("pending conversations", self.0.read(read).await)
    }
}
