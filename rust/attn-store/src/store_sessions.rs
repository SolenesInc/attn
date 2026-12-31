//! The sessions of `store.go`. The rest of that file is in `store.rs`.

use std::collections::HashSet;
use std::time::SystemTime;

use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_foundation::launchmodel::{LaunchModel, ModelChoice};
use attn_machine::jobs::NewJob;
use attn_protocol::{ProfileID, SavedPath, Session, SessionID, TerminalID};
use attn_rt::bus::Event;
use attn_rt::gojson::{from_json, is_default, to_json};
use attn_rt::{clock, gojson, golang};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::activity::apply_activity;
use crate::asks::close_session_asks;
use crate::bot_messages::forget_messages_of_removed_bots;
use crate::bot_versions::delete_bot_versions;
use crate::error::{Doing, Result, StoreError};
use crate::files::Files;
use crate::job_store::enqueue_in;
use crate::session_labels::SessionLabels;
use crate::session_ledger::{session_closed_in, session_is_closed};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;
use crate::turn::{TurnStamps, apply_turn_stamps};
use crate::{bus, profiles};

/// The run of a harness's driver, and how far its reports were read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentDriverReportCursor {
    pub route: String,
    pub terminal_id: TerminalID,
    pub plugin_name: String,
    pub run_id: String,
    pub seq: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveAgentDriverRun {
    pub session_id: SessionID,
    pub run_id: String,
    pub metadata: String,
    pub seq: u64,
    pub plugin_name: String,
}

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    pub struct TerminalCommand {
        pub argv: Vec<String>,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub outpost_id: String,
    }

    /// How a session was launched, to launch it so again.
    #[derive(Clone, PartialEq, Serialize)]
    pub struct LaunchIntent {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub command: Option<TerminalCommand>,
        #[serde(skip_serializing_if = "is_default")]
        pub yolo_mode: bool,
        /// An `ApprovalRoute`, or what another build wrote.
        #[serde(skip_serializing_if = "String::is_empty")]
        pub approval_route: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub executable: String,
        /// The recorded model of a terminal session. A chat keeps its own in its log's head.
        #[serde(skip_serializing_if = "LaunchModel::is_unknown")]
        pub model: LaunchModel,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub effort: String,
        #[serde(skip_serializing_if = "is_default")]
        pub asks: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub agent_tools: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub vent: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub tool_vents: bool,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub experimental: Vec<String>,
        #[serde(skip_serializing_if = "UnattendedLaunchSpec::is_zero")]
        pub unattended_launch: UnattendedLaunchSpec,
    }
}
to_json!(TerminalCommand, LaunchIntent);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatHarness {
    pub agent: String,
    pub model: LaunchModel,
    pub effort: String,
    pub agent_tools: bool,
}

impl LaunchIntent {
    /// The model that the session launched with, which an unattended launch keeps in its contract.
    pub fn launched_model(&self) -> LaunchModel {
        let recorded = match self.model.is_unknown() {
            true => &self.unattended_launch.model,
            false => self.model.id(),
        };
        ModelChoice::from(recorded)
            .named()
            .map(LaunchModel::recorded)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn switched(self, to: &ChatHarness) -> LaunchIntent {
        let unattended_launch = match self.unattended_launch.is_zero() {
            true => self.unattended_launch,
            false => UnattendedLaunchSpec {
                agent: to.agent.clone(),
                model: to.model.id().into(),
                effort: to.effort.clone(),
                advisor: String::new(),
                executable: String::new(),
                ..self.unattended_launch
            },
        };
        LaunchIntent {
            model: to.model.clone(),
            effort: to.effort.clone(),
            executable: String::new(),
            agent_tools: to.agent_tools,
            unattended_launch,
            ..self
        }
    }
}

pub(crate) fn seq(row: &Row, column: usize) -> rusqlite::Result<u64> {
    let seq: i64 = row.get(column)?;
    u64::try_from(seq).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, seq))
}

/// A seq as SQLite holds it. Go's driver refuses a larger one in these words, with the number of the argument.
pub(crate) fn stored_seq(seq: u64, argument: usize) -> Result<i64> {
    i64::try_from(seq).map_err(|_| {
        StoreError::new(format!(
            "sql: converting argument ${argument} type: uint64 values with high bit set are not supported"
        ))
    })
}

const SESSIONS: &str = "SELECT id, user_label, harness_title, agent, kind, directory, profile_id, branch, is_worktree, main_repo, repository, repository_origin, state, state_since, state_updated_at, last_model_request_at, context_window_cap, parent_session_id, activity, activity_at, last_seen, turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, succeeds, priority, host, command_terminal, (transcript_path != '' OR agent_driver_transcript_path != ''),
		CASE WHEN kind != 'chat' AND json_valid(launch_intent) THEN NULLIF(COALESCE(launch_intent ->> '$.model', launch_intent ->> '$.unattended_launch.model'), 'default') END, failure, pick_failure
		FROM sessions_with_runtime WHERE";

const DRIVER_RUNS: &str =
    "SELECT id, agent_driver_run_id, agent_metadata, agent_driver_report_seq, agent_driver_plugin_name
		FROM sessions_with_runtime
		WHERE";

fn driver_run(row: &Row) -> rusqlite::Result<ActiveAgentDriverRun> {
    let text = |column| Ok::<_, rusqlite::Error>(row.get::<String>(column)?.trim().to_string());
    Ok(ActiveAgentDriverRun {
        session_id: row.scalar(0)?,
        run_id: text(1)?,
        metadata: text(2)?,
        seq: seq(row, 3)?,
        plugin_name: text(4)?,
    })
}

fn by_session(mut runs: Vec<ActiveAgentDriverRun>) -> Vec<ActiveAgentDriverRun> {
    runs.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    runs
}

/// Tables whose rows go with their session.
const SESSION_OWNED_TABLES: [&str; 10] = [
    "session_message_positions",
    "chat_last_reads",
    "session_runtime",
    "session_exit_screens",
    "session_files",
    "session_focus",
    "session_launches",
    "inbox_doorbells",
    "phone_push_bells",
    "bots",
];

fn refuse_joining_deleted_profile(conn: &Connection, session: &Session) -> Result<()> {
    if session.profile_id.is_empty() {
        return Ok(());
    }
    let current: Option<String> = conn
        .value(
            "SELECT profile_id FROM sessions WHERE id = ?",
            [session.id.as_str()],
        )
        .optional()?;
    if current.is_some_and(|current| !current.is_empty()) {
        return Ok(());
    }
    profiles::load_live_profile(conn, session.profile_id.as_str()).map(drop)
}

impl Files<'_> {
    fn session(&self, row: &Row) -> rusqlite::Result<Session> {
        let text = |column| row.get::<String>(column);
        let filled = |column| row.filled(column);
        let set = |column| Ok::<_, rusqlite::Error>(row.get::<i64>(column)? != 0);
        let at = |column| Ok::<_, rusqlite::Error>(parse_store_time(&row.get::<String>(column)?));
        let labels = SessionLabels {
            user_label: text(1)?,
            harness_title: text(2)?,
        };
        let (id, agent, directory) = (text(0)?, text(3)?, text(5)?);
        let mut session = Session {
            label: labels.shown(&id, &directory, &agent),
            id: SessionID::new(id),
            agent,
            directory: directory.into(),
            kind: attn_protocol::SessionKind::from_wire(text(4)?),
            profile_id: ProfileID::new(text(6)?),
            branch: filled(7)?,
            is_worktree: (row.get::<i64>(8)? == 1).then_some(true),
            main_repo: filled(9)?,
            repository: filled(10)?,
            repository_origin: filled(11)?,
            state: attn_protocol::SessionState::from_wire(text(12)?),
            state_since: text(13)?,
            state_updated_at: text(14)?,
            last_model_request_at: filled(15)?,
            context_window_cap: Some(row.get(16)?).filter(|cap| *cap > 0),
            parent_session_id: row.filled_scalar(17)?,
            last_seen: text(20)?,
            succeeds: row.filled_scalar(25)?,
            priority: set(26)?.then_some(true),
            host: Some(self.wire_host(text(27)?)).filter(|host| !host.is_empty()),
            command_terminal: set(28)?.then_some(true),
            conversation_started: set(29)?.then_some(true),
            model: row.filled(30)?,
            failure: filled(31)?.map(attn_protocol::ChatFailureKind::from_wire),
            pick_failure: filled(32)?.map(attn_protocol::ChatFailureKind::from_wire),
            ..Session::default()
        };
        let (line, stamp) = (filled(18)?, filled(19)?);
        apply_activity(&mut session, line, stamp);
        let stamps = TurnStamps {
            opened_at: at(21)?,
            settled_at: at(22)?,
            snoozed_until: at(23)?,
            agent_at: at(24)?,
            ..TurnStamps::default()
        };
        apply_turn_stamps(&mut session, &stamps);
        Ok(session)
    }

    /// The open session, and whether it is a copy.
    pub(crate) fn open_session(&self, id: &str) -> (Option<Session>, bool) {
        let (kept, generation) = (&self.store.session_rows, self.store.writes.sessions());
        if let Some(found) = kept.session(id, generation) {
            return found;
        }
        let (conn, copied) = self.of_session(id);
        let query = format!("{SESSIONS} id = ? AND closed_at = ''");
        let found = conn.one(&query, [id], |row| self.session(row)).optional();
        match found {
            Ok(Some(session)) => {
                kept.keep_session(id, generation, Some(session.clone()), copied);
                (Some(session), copied)
            }
            Ok(None) => {
                kept.keep_session(id, generation, None, false);
                (None, false)
            }
            Err(_) => (None, false),
        }
    }

    fn open_sessions(&self, conn: &Connection, state: &str) -> Vec<Session> {
        let read = |row: &Row| self.session(row);
        if state.is_empty() {
            let query = format!("{SESSIONS} closed_at = '' ORDER BY id");
            return conn.readable(&query, [], read).unwrap_or_default();
        }
        let query = format!("{SESSIONS} state = ? AND closed_at = '' ORDER BY id");
        conn.readable(&query, [state], read).unwrap_or_default()
    }

    /// Go's addCheckedIn. It hands back the session with the agent and the kind that were saved.
    pub(crate) fn add_checked_in(
        &self,
        conn: &Connection,
        mut session: Session,
        user_label: &str,
        reject_teardown: bool,
    ) -> Result<Session> {
        let id = session.id.clone();
        if reject_teardown {
            let closing: bool = conn
                .value(
                    "SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)",
                    [id.as_str()],
                )
                .doing(|| format!("check session {id} teardown before insert"))?;
            if closing {
                return Err(StoreError::new(format!("session {id} is closing")));
            }
        }
        if session_closed_in(conn, id.as_str()) {
            return Err(session_is_closed().context(format!("add session {id}")));
        }
        refuse_joining_deleted_profile(conn, &session).doing(|| format!("add session {id}"))?;
        session.agent = golang::text::to_lower(&session.agent).trim().to_string();
        if session.agent.is_empty() {
            let refusal = format!("add session {id}: it names no agent");
            return Err(StoreError::new(refusal));
        }
        if session.kind.is_empty() {
            session.kind = attn_protocol::SessionKind::Terminal;
        }
        conn.exec(
            "INSERT INTO sessions
		(id, user_label, agent, kind, directory, profile_id, parent_session_id, priority, created_at, host, command_terminal)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(id) DO UPDATE SET
			agent = excluded.agent,
			directory = excluded.directory,
			profile_id = CASE WHEN sessions.profile_id = '' THEN excluded.profile_id ELSE sessions.profile_id END,
			parent_session_id = excluded.parent_session_id",
            params![
                id.as_str(),
                user_label,
                session.agent,
                session.kind.as_str(),
                session.directory.as_unverified_str(),
                session.profile_id.as_str(),
                session
                    .parent_session_id
                    .as_ref()
                    .map_or("", SessionID::as_str),
                session.priority.unwrap_or_default(),
                golang::rfc3339_nano(clock::process().wall()),
                self.store.stored_host(session.host.as_deref()),
                session.command_terminal.unwrap_or_default(),
            ],
        )
        .doing(|| format!("insert session {id}"))?;
        Ok(session)
    }

    fn delete_session_rows(
        &self,
        id: &str,
        closed_ask_fact: &str,
        following: Option<NewJob>,
    ) -> Result<Vec<String>> {
        let tx = self.begin()?;
        delete_bot_versions(&tx, "session_id", id).doing(|| "drop bot_versions")?;
        let asks = close_session_asks(&tx, id, false)?;
        let own_address = format!("session:{id}");
        for (table, query, of) in [
            (
                "terminal_bindings",
                "DELETE FROM terminal_bindings WHERE session_id = ?",
                id,
            ),
            ("sessions", "DELETE FROM sessions WHERE id = ?", id),
            (
                "session_pull_requests",
                "DELETE FROM session_pull_requests WHERE session_id=? AND NOT EXISTS(SELECT 1 FROM pull_request_watches w WHERE w.session_id=session_pull_requests.session_id AND w.pr_id=session_pull_requests.pr_id AND w.address NOT LIKE 'session:%')",
                id,
            ),
            (
                "pull_request_watches",
                "DELETE FROM pull_request_watches WHERE address=?",
                &own_address,
            ),
            (
                "approval_rules",
                "DELETE FROM approval_rules WHERE scope = 'session' AND made_in = ?",
                id,
            ),
        ] {
            tx.exec(query, [of]).doing(|| format!("drop {table}"))?;
        }
        for table in SESSION_OWNED_TABLES {
            tx.exec(&format!("DELETE FROM {table} WHERE session_id = ?"), [id])
                .doing(|| format!("drop {table}"))?;
        }
        forget_messages_of_removed_bots(&tx).doing(|| "drop bot_messages")?;
        bus::append_facts_for_ids(&tx, closed_ask_fact, &asks, self.store.clock.wall())?;
        if let Some(job) = following {
            enqueue_in(&tx, job, self.store.clock.now()).doing(|| "job after the removal")?;
        }
        tx.commit()?;
        Ok(asks)
    }

    fn prepare_teardown(
        &self,
        id: &str,
        terminal_id: &str,
        current: Option<AgentDriverReportCursor>,
        now: SystemTime,
        create: bool,
    ) -> Result<Option<AgentDriverReportCursor>> {
        let tx = self
            .begin()
            .doing(|| format!("begin session {id} teardown"))?;
        let marked = tx
            .one(
                "SELECT driver_plugin_name, driver_run_id, driver_report_seq, driver_terminal_id
		FROM session_teardown_tombstones WHERE session_id = ?",
                [id],
                |row| {
                    Ok(AgentDriverReportCursor {
                        plugin_name: row.get(0)?,
                        run_id: row.get(1)?,
                        seq: seq(row, 2)?,
                        terminal_id: row.scalar(3)?,
                        ..AgentDriverReportCursor::default()
                    })
                },
            )
            .optional()
            .doing(|| format!("read session {id} teardown owner"))?;
        if marked.is_none() && !create {
            return Ok(None);
        }
        let mut run = marked.unwrap_or_default();
        if run.run_id.is_empty() {
            let owner = match current {
                Some(current) => Some(current),
                None => tx
                    .one(
                        "SELECT agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_driver_route
			FROM sessions_with_runtime WHERE id = ?",
                        [id],
                        driver_cursor,
                    )
                    .optional()
                    .doing(|| format!("read session {id} driver owner"))?,
            };
            if let Some(owner) = owner {
                run = AgentDriverReportCursor {
                    terminal_id: run.terminal_id,
                    ..owner
                };
            }
        }
        if run.terminal_id.is_empty() {
            run.terminal_id = TerminalID::new(terminal_id);
        }
        run.plugin_name = run.plugin_name.trim().into();
        run.run_id = run.run_id.trim().into();
        let persisting = || format!("persist session {id} teardown owner");
        let seq = stored_seq(run.seq, 5).doing(persisting)?;
        tx.exec(
            "INSERT INTO session_teardown_tombstones
		(session_id, requested_at, driver_plugin_name, driver_run_id, driver_report_seq, driver_terminal_id)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT(session_id) DO UPDATE SET requested_at = excluded.requested_at,
 driver_terminal_id = CASE WHEN session_teardown_tombstones.driver_terminal_id = '' THEN excluded.driver_terminal_id ELSE session_teardown_tombstones.driver_terminal_id END,
			driver_plugin_name = CASE WHEN session_teardown_tombstones.driver_run_id = '' THEN excluded.driver_plugin_name ELSE session_teardown_tombstones.driver_plugin_name END,
			driver_run_id = CASE WHEN session_teardown_tombstones.driver_run_id = '' THEN excluded.driver_run_id ELSE session_teardown_tombstones.driver_run_id END,
			driver_report_seq = CASE WHEN session_teardown_tombstones.driver_run_id = '' THEN excluded.driver_report_seq ELSE session_teardown_tombstones.driver_report_seq END",
            params![
                id,
                golang::rfc3339_nano_local(now),
                run.plugin_name,
                run.run_id,
                seq,
                run.terminal_id.as_str()
            ],
        )
        .doing(persisting)?;
        tx.commit()
            .doing(|| format!("commit session {id} teardown"))?;
        Ok(Some(run))
    }
}

fn driver_cursor(row: &Row) -> rusqlite::Result<AgentDriverReportCursor> {
    Ok(AgentDriverReportCursor {
        plugin_name: row.get(0)?,
        run_id: row.get(1)?,
        seq: seq(row, 2)?,
        route: row.get(3)?,
        ..AgentDriverReportCursor::default()
    })
}

/// The sessions, and what each was launched with.
impl Store {
    /// Adds a session, or renews the agent, the folder and the parent of an open one. The label goes only with a new row.
    /// The answer is the session with the agent and the kind that were saved.
    pub async fn add_checked(&self, session: Session, user_label: &str) -> Result<Session> {
        self.add(session, user_label, false).await
    }

    /// Refuses a session that is closing.
    pub async fn add_checked_unless_teardown(
        &self,
        session: Session,
        user_label: &str,
    ) -> Result<Session> {
        self.add(session, user_label, true).await
    }

    async fn add(
        &self,
        session: Session,
        user_label: &str,
        reject_teardown: bool,
    ) -> Result<Session> {
        let label = user_label.to_string();
        self.0
            .locked(move |files| {
                files.add_checked_in(files.home(), session, &label, reject_teardown)
            })
            .await
    }

    /// Removes the session and what goes with it, open or closed. A copy stays. The answer are the asks that went too.
    pub async fn remove_session(&self, id: &str, closed_ask_fact: &str) -> Vec<String> {
        let removed = self.remove_session_followed_by(id, closed_ask_fact, None);
        removed.await.unwrap_or_default()
    }

    /// Removes the session, and saves the job that must follow with that. None when the session stays.
    pub async fn remove_session_followed_by(
        &self,
        id: &str,
        closed_ask_fact: &str,
        following: Option<NewJob>,
    ) -> Option<Vec<String>> {
        let failed = format!("Remove: session {id}");
        let (id, fact) = (id.to_string(), closed_ask_fact.to_string());
        let remove = move |files: &mut Files| {
            if files.of_session(&id).1 {
                return Ok(None);
            }
            let asks = files.delete_session_rows(&id, &fact, following)?;
            files.forget_session_cost(&id);
            files.unplace_sessions("Remove", "session_id = ?", [&id]);
            files.announce_terminal_bindings();
            Ok(Some(asks))
        };
        self.0.or_log(failed, self.0.locked(remove).await)
    }

    /// Go's Get: the session while it is open.
    pub(crate) async fn session(&self, id: &str) -> Option<Session> {
        let id = id.to_string();
        let read = self.0.read(move |files| Ok(files.open_session(&id).0));
        read.await.unwrap_or_default()
    }

    pub async fn session_kind(&self, id: &str) -> Option<attn_protocol::SessionKind> {
        if id.is_empty() {
            return None;
        }
        if let Some(session) = self.session(id).await {
            return Some(session.kind);
        }
        let entry = self.session_ledger_entry(id).await;
        entry.map(|entry| entry.kind)
    }

    /// Go's List: the open sessions by their label, of one state or of any for "".
    pub(crate) async fn sessions(&self, state: &str) -> Vec<Session> {
        let state = state.to_string();
        let read = move |files: &Files| {
            let mut seen = HashSet::new();
            let mut found: Vec<Session> = files
                .all()
                .flat_map(|conn| files.open_sessions(conn, &state))
                .filter(|session| seen.insert(session.id.clone()))
                .collect();
            found.sort_by(|a, b| (&a.label, &a.id).cmp(&(&b.label, &b.id)));
            Ok(found)
        };
        self.0.read(read).await.unwrap_or_default()
    }

    /// No profile has no sessions.
    pub(crate) async fn sessions_of_profile(&self, profile_id: &str, state: &str) -> Vec<Session> {
        if profile_id.is_empty() {
            return Vec::new();
        }
        let mut sessions = self.sessions(state).await;
        sessions.retain(|session| session.profile_id.as_str() == profile_id);
        sessions
    }

    pub(crate) async fn started_conversation_directories(&self, profile_id: &str) -> Vec<String> {
        self.started(
            profile_id,
            "SELECT DISTINCT s.directory FROM sessions s LEFT JOIN session_runtime r ON r.session_id = s.id
		WHERE s.profile_id = ? AND s.agent != ? AND (s.transcript_path != '' OR r.agent_driver_transcript_path != '')",
        )
        .await
    }

    pub(crate) async fn started_repository_origins(&self, profile_id: &str) -> Vec<String> {
        self.started(
            profile_id,
            "SELECT DISTINCT r.repository_origin FROM sessions s JOIN session_runtime r ON r.session_id = s.id
		WHERE s.profile_id = ? AND s.agent != ? AND r.repository_origin != '' AND (s.transcript_path != '' OR r.agent_driver_transcript_path != '')",
        )
        .await
    }

    async fn started(&self, profile_id: &str, query: &'static str) -> Vec<String> {
        let profile = profile_id.to_string();
        let read = move |files: &Files| {
            Ok(files
                .home()
                .readable(query, [&profile, "shell"], |row| row.get(0))?)
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn has_session_in_directory(&self, directory: &str) -> bool {
        let directory = directory.to_string();
        let read = move |files: &Files| {
            Ok(files.all().any(|conn| {
                conn.value(
                    "SELECT COUNT(*) FROM sessions_with_runtime WHERE directory = ? AND state != ? AND closed_at = ''",
                    [&directory, "idle"],
                )
                .is_ok_and(|count: i64| count > 0)
            }))
        };
        self.0.read(read).await.unwrap_or_default()
    }

    /// The facts are in the log only if the session is open.
    pub(crate) async fn update_session_label(
        &self,
        id: &str,
        label: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (id, label) = (id.to_string(), label.to_string());
        let query = "UPDATE sessions SET user_label = ? WHERE id = ? AND closed_at = ''";
        let update = move |files: &mut Files| {
            if facts.is_empty() {
                let updated = files.home().exec(query, [&label, &id]);
                return updated.map(drop).map_err(|err| {
                    let failed = format!("UpdateSessionLabel: failed for session {id}: {err}");
                    files.store.log(failed);
                    err.into()
                });
            }
            let tx = files.begin()?;
            if tx.exec(query, [&label, &id])? > 0 {
                bus::append(&tx, &facts, files.store.clock.wall())?;
            }
            Ok(tx.commit()?)
        };
        self.0.locked(update).await
    }

    /// Moves a chat to another harness.
    pub async fn set_session_agent(
        &self,
        id: &str,
        to: ChatHarness,
        facts: Vec<Event>,
    ) -> Result<()> {
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let tx = files.begin()?;
            let found: Option<(String, String, String)> = tx
                .one(
                    "SELECT agent, kind, launch_intent FROM sessions WHERE id = ? AND closed_at = ''",
                    [&id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let of_session = || format!("session {id}");
            let Some((was, kind, intent)) = found else {
                return Err(session_is_closed().context(of_session()));
            };
            if kind != "chat" {
                let refusal = StoreError::new("a terminal session keeps its harness");
                return Err(refusal.context(of_session()));
            }
            if was == to.agent {
                return Ok(());
            }
            let intent: LaunchIntent = match intent.trim() {
                "" => LaunchIntent::default(),
                _ => gojson::parse(intent.as_bytes())
                    .doing(|| format!("session {id}'s launch intent"))?,
            };
            let replaced = golang::json(&intent.switched(&to))?;
            tx.exec(
                "UPDATE sessions SET agent = ?, launch_intent = ? WHERE id = ?",
                [&to.agent, &replaced, &id],
            )?;
            bus::append(&tx, &facts, files.store.clock.wall())?;
            Ok(tx.commit()?)
        };
        self.0.locked(set).await
    }

    /// Records the model that a terminal session runs now. Says whether it was another one.
    pub async fn set_terminal_model(
        &self,
        id: &str,
        model: LaunchModel,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let tx = files.begin()?;
            let stored: Option<String> = tx
                .one(
                    "SELECT launch_intent FROM sessions
		WHERE id = ? AND kind != 'chat' AND launch_intent != '' AND closed_at = ''",
                    [&id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(stored) = stored else {
                return Ok(false);
            };
            let mut intent: LaunchIntent = gojson::parse(stored.as_bytes())
                .doing(|| format!("session {id}'s launch intent"))?;
            if intent.model == model {
                return Ok(false);
            }
            if !intent.unattended_launch.is_zero() {
                intent.unattended_launch.model = model.id().into();
            }
            intent.model = model;
            tx.exec(
                "UPDATE sessions SET launch_intent = ? WHERE id = ?",
                [&golang::json(&intent)?, &id],
            )?;
            bus::append(&tx, &facts, files.store.clock.wall())?;
            tx.commit()?;
            Ok(true)
        };
        self.0.locked(set).await
    }

    /// Another conversation takes the transcript of the last one with it.
    pub async fn set_resume_session_id(&self, id: &str, resume_session_id: &str) {
        let failed = format!("SetResumeSessionID: failed for session {id}");
        let (id, resume) = (id.to_string(), resume_session_id.trim().to_string());
        let set = move |files: &mut Files| {
            files.home().exec(
                "UPDATE sessions
		SET resume_session_id = ?,
			transcript_path = CASE
				WHEN ? != '' AND resume_session_id = ? THEN transcript_path
				ELSE ''
			END
		WHERE id = ? AND closed_at = ''",
                [&resume, &resume, &resume, &id],
            )?;
            Ok(())
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }

    pub async fn resume_session_id(&self, id: &str) -> String {
        self.session_conversation(id).await.native_id
    }

    pub async fn session_transcript_path(&self, id: &str) -> SavedPath {
        self.session_conversation(id).await.transcript_path
    }

    pub async fn set_launch_intent(&self, id: &str, intent: LaunchIntent) -> Result<()> {
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let changed = files.home().exec(
                "UPDATE sessions SET launch_intent = ?, command_terminal = ? WHERE id = ? AND closed_at = ''",
                params![golang::json(&intent)?, intent.command.is_some(), id],
            )?;
            if changed == 0 {
                return Err(StoreError::new(format!("session {id} is no longer open")));
            }
            Ok(())
        };
        self.0.locked(set).await
    }

    pub async fn launch_intent(&self, id: &str) -> Option<LaunchIntent> {
        let id = id.to_string();
        let read = move |files: &Files| {
            let query = "SELECT launch_intent FROM sessions WHERE id = ?";
            let intent: String = files.of_session(&id).0.value(query, [&id])?;
            if intent.trim().is_empty() {
                return Ok(None);
            }
            Ok(gojson::parse(intent.as_bytes())
                .map_err(|err| {
                    files.store.log(format!(
                        "LaunchIntent: failed to unmarshal launch intent for session {id}: {err}"
                    ));
                })
                .ok())
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn mark_session_intentional_close(&self, id: &str, now: SystemTime) -> Result<()> {
        let id = id.to_string();
        let mark = move |files: &mut Files| {
            files
                .home()
                .exec(
                    "INSERT INTO session_teardown_tombstones (session_id, requested_at)
		VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET requested_at = excluded.requested_at",
                    [&id, &golang::rfc3339_nano_local(now)],
                )
                .doing(|| format!("mark session {id} intentional close"))?;
            Ok(())
        };
        self.0.locked(mark).await
    }

    pub async fn session_close_intentional_checked(&self, id: &str) -> Result<bool> {
        let id = id.to_string();
        let read = move |files: &Files| {
            files
                .home()
                .value(
                    "SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)",
                    [&id],
                )
                .doing(|| format!("read session {id} teardown intent"))
        };
        self.0.read(read).await
    }

    /// A session whose mark cannot be read counts as closed on purpose.
    pub async fn session_close_intentional(&self, id: &str) -> bool {
        let intentional = self.session_close_intentional_checked(id).await;
        intentional.unwrap_or_else(|err| {
            self.0.log(format!("SessionCloseIntentional: {err}"));
            true
        })
    }

    /// Marks the session as closing. The answer is the driver's run that the close has to end, which stays the first one.
    pub async fn prepare_session_teardown(
        &self,
        id: &str,
        terminal_id: &str,
        current: AgentDriverReportCursor,
        now: SystemTime,
    ) -> Result<AgentDriverReportCursor> {
        let (id, terminal) = (id.to_string(), terminal_id.to_string());
        let prepare = move |files: &mut Files| {
            let run = files.prepare_teardown(&id, &terminal, Some(current), now, true)?;
            Ok(run.unwrap_or_default())
        };
        self.0.locked(prepare).await
    }

    /// The same for a session that is marked already, or None for one that is not.
    pub async fn prepare_existing_session_teardown(
        &self,
        id: &str,
        now: SystemTime,
    ) -> Result<Option<AgentDriverReportCursor>> {
        let id = id.to_string();
        self.0
            .locked(move |files| files.prepare_teardown(&id, "", None, now, false))
            .await
    }

    pub async fn session_teardown_intent_ids(&self) -> Vec<SessionID> {
        let query = "SELECT session_id FROM session_teardown_tombstones";
        let read =
            move |files: &Files| Ok(files.home().readable(query, [], |row| row.scalar(0))?);
        self.0.read(read).await.unwrap_or_default()
    }

    /// True for the one caller who takes the run from the mark.
    pub async fn claim_session_teardown_driver_run(&self, id: &str, run_id: &str) -> Result<bool> {
        let (id, run) = (id.to_string(), run_id.to_string());
        let claim = move |files: &mut Files| {
            let claimed = files
                .home()
                .exec(
                    "UPDATE session_teardown_tombstones
		SET driver_plugin_name = '', driver_run_id = '', driver_report_seq = 0
		WHERE session_id = ? AND driver_run_id = ?",
                    [&id, &run],
                )
                .doing(|| format!("claim session {id} teardown driver run"))?;
            Ok(claimed == 1)
        };
        self.0.locked(claim).await
    }

    pub async fn cancel_session_teardown(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        let query = "DELETE FROM session_teardown_tombstones WHERE session_id = ?";
        self.0
            .locked(move |files| Ok(files.home().exec(query, [&id]).map(drop)?))
            .await
    }

    pub async fn clear_session_intentional_close(&self, id: &str) {
        let failed = format!("ClearSessionIntentionalClose: failed for session {id}");
        self.0
            .or_log(failed, self.cancel_session_teardown(id).await)
    }

    pub async fn agent_metadata(&self, id: &str) -> String {
        self.text_of_runtime(
            id,
            "SELECT agent_metadata FROM sessions_with_runtime WHERE id = ?",
        )
        .await
    }

    pub async fn agent_driver_transcript_path(&self, id: &str) -> String {
        self.text_of_runtime(
            id,
            "SELECT agent_driver_transcript_path FROM sessions_with_runtime WHERE id = ?",
        )
        .await
    }

    async fn text_of_runtime(&self, id: &str, query: &'static str) -> String {
        let id = id.to_string();
        let read = move |files: &Files| {
            let text: String = files.of_runtime(&id).0.value(query, [&id])?;
            Ok(text.trim().to_string())
        };
        self.0.read(read).await.unwrap_or_default()
    }

    /// The runs of one plugin in open sessions, without its name.
    pub async fn agent_driver_runs(&self, plugin_name: &str) -> Vec<ActiveAgentDriverRun> {
        let plugin = plugin_name.trim().to_string();
        if plugin.is_empty() {
            return Vec::new();
        }
        let read = move |files: &Files| {
            let query = format!(
                "{DRIVER_RUNS} agent_driver_plugin_name = ? AND agent_driver_run_id <> '' AND closed_at = ''
		ORDER BY id"
            );
            let unnamed = |row: &Row| {
                Ok(ActiveAgentDriverRun {
                    plugin_name: String::new(),
                    ..driver_run(row)?
                })
            };
            let mut runs = Vec::new();
            for conn in files.all() {
                match conn.all(&query, [&plugin], unnamed) {
                    Ok(found) => runs.extend(found),
                    Err(err) => {
                        files
                            .store
                            .log(format!("list agent driver runs for {plugin}: {err}"));
                    }
                }
            }
            Ok(by_session(runs))
        };
        self.0
            .or_log("list agent driver runs", self.0.read(read).await)
    }

    pub async fn plugin_driver_runs(&self) -> Vec<ActiveAgentDriverRun> {
        let read = |files: &Files| {
            let query = format!(
                "{DRIVER_RUNS} agent_driver_plugin_name <> '' AND agent_driver_run_id <> '' AND closed_at = ''
		ORDER BY id"
            );
            let mut runs = Vec::new();
            for conn in files.all() {
                match conn.all(&query, [], driver_run) {
                    Ok(found) => runs.extend(found),
                    Err(err) => files.store.log(format!("list plugin driver runs: {err}")),
                }
            }
            Ok(by_session(runs))
        };
        self.0
            .or_log("list plugin driver runs", self.0.read(read).await)
    }

    pub async fn agent_driver_run(&self, id: &str) -> AgentDriverReportCursor {
        let id = id.to_string();
        let read = move |files: &Files| {
            let (kept, generation) = (&files.store.session_rows, files.store.writes.sessions());
            if let Some(cursor) = kept.driver(&id, generation) {
                return Ok(cursor);
            }
            let read = files.of_runtime(&id).0.one(
                "SELECT agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_driver_route FROM sessions_with_runtime WHERE id = ?",
                [&id],
                driver_cursor,
            )?;
            let cursor = AgentDriverReportCursor {
                plugin_name: read.plugin_name.trim().into(),
                run_id: read.run_id.trim().into(),
                ..read
            };
            kept.keep_driver(&id, generation, cursor.clone());
            Ok(cursor)
        };
        self.0.read(read).await.unwrap_or_default()
    }
}
