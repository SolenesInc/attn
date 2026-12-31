use std::time::SystemTime;

use attn_garden::inbox::Item;
use attn_protocol::{AskCommandRunState, SessionID};
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{OptionalExtension, params};

use crate::asks::{OPEN_ASK, parse_sortable};
use crate::bus::append;
use crate::error::{Kind, Result, StoreError};
use crate::inbox::put_new_inbox;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// One run of a command of an ask.
#[derive(Debug, Clone)]
pub struct AskCommandRun {
    pub ask_id: String,
    pub command: i64,
    pub run: i64,
    pub session_id: SessionID,
    pub host: String,
    pub state: AskCommandRunState,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<i64>,
    pub why: String,
    /// None is Go's zero time.
    pub started_at: Option<SystemTime>,
}

const ASK_COMMAND_RUN_COLUMNS: &str =
    "ask_id, command, run, session_id, host, state, exit_code, duration_ms, why, started_at";

fn command_run(row: &Row) -> rusqlite::Result<AskCommandRun> {
    Ok(AskCommandRun {
        ask_id: row.get(0)?,
        command: row.get(1)?,
        run: row.get(2)?,
        session_id: row.scalar(3)?,
        host: row.get(4)?,
        state: AskCommandRunState::from_wire(row.get::<String>(5)?),
        exit_code: row.get(6)?,
        duration_ms: row.get(7)?,
        why: row.get(8)?,
        started_at: parse_sortable(&row.get::<String>(9)?).filter(|at| *at != golang::zero_time()),
    })
}

impl Store {
    /// The run of an open ask, with its number.
    pub async fn start_ask_command_run(&self, run: AskCommandRun) -> Result<AskCommandRun> {
        self.0
            .locked(move |files| {
                let mut run = run;
                run.state = AskCommandRunState::Running;
                let query = format!("INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at)
		SELECT ?, ?, COALESCE((SELECT MAX(run) FROM ask_command_runs WHERE ask_id = ? AND command = ?), 0) + 1, ?, ?, ?, ?
		WHERE EXISTS (SELECT 1 FROM asks WHERE id = ? AND {OPEN_ASK})
		RETURNING run");
                let started_at =
                    golang::sortable(run.started_at.unwrap_or_else(golang::zero_time));
                let args = params![
                    run.ask_id,
                    run.command,
                    run.ask_id,
                    run.command,
                    run.session_id.as_str(),
                    run.host,
                    run.state.as_str(),
                    started_at,
                    run.ask_id
                ];
                let started: Option<i64> = files.home().value(&query, args).optional()?;
                run.run = started
                    .ok_or_else(|| StoreError::of(Kind::AskNotOpen, "the ask is not open"))?;
                Ok(run)
            })
            .await
    }

    /// False for a run that has ended.
    pub async fn end_ask_command_run(
        &self,
        run: AskCommandRun,
        notice: Option<Item>,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let changed = tx.exec(
                    "UPDATE ask_command_runs SET state = ?, exit_code = ?, duration_ms = ?, why = ? WHERE ask_id = ? AND command = ? AND run = ? AND state = ?",
                    params![
                        run.state.as_str(),
                        run.exit_code,
                        run.duration_ms,
                        run.why,
                        run.ask_id,
                        run.command,
                        run.run,
                        AskCommandRunState::Running.as_str()
                    ],
                )?;
                if changed == 0 {
                    return Ok(false);
                }
                if let Some(notice) = &notice {
                    put_new_inbox(&tx, notice, at)?;
                }
                append(&tx, &facts, at)?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    pub async fn end_running_ask_command_runs(
        &self,
        started_before: SystemTime,
        why: &str,
    ) -> Result<()> {
        let why = why.to_string();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE ask_command_runs SET state = ?, why = ? WHERE state = ? AND started_at < ?",
                    params![
                        AskCommandRunState::NotEnded.as_str(),
                        why,
                        AskCommandRunState::Running.as_str(),
                        golang::sortable(started_before)
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn ask_command_runs(&self, ask_id: &str) -> Result<Vec<AskCommandRun>> {
        let ask_id = ask_id.to_string();
        self.0
            .read(move |files| {
                let query = format!("SELECT {ASK_COMMAND_RUN_COLUMNS} FROM ask_command_runs WHERE ask_id = ? ORDER BY command, run");
                Ok(files.home().all(&query, [ask_id], command_run)?)
            })
            .await
    }
}
