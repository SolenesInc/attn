use std::time::SystemTime;

use attn_protocol::ModuleCommandOutcome;
use attn_rt::golang;
use rusqlite::{OptionalExtension, params};

use crate::error::Result;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// One run of a module's command. An empty outcome means that it still runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleCommandRun {
    pub profile_id: String,
    pub run_id: String,
    pub module: String,
    pub command: String,
    pub program: String,
    pub caller: String,
    pub outcome: ModuleCommandOutcome,
    pub reason: String,
    /// JSON.
    pub result: Option<String>,
    pub started_at: SystemTime,
}

fn started_at(text: &str) -> SystemTime {
    let nine_digits = text.as_bytes().get(19..30).is_some_and(|fraction| {
        fraction[1..10].iter().all(u8::is_ascii_digit) && !fraction[10].is_ascii_digit()
    });
    golang::parse_rfc3339(text)
        .filter(|_| nine_digits)
        .unwrap_or_else(golang::zero_time)
}

fn run(row: &Row) -> rusqlite::Result<ModuleCommandRun> {
    Ok(ModuleCommandRun {
        profile_id: row.get(0)?,
        run_id: row.get(1)?,
        module: row.get(2)?,
        command: row.get(3)?,
        program: row.get(4)?,
        caller: row.get(5)?,
        outcome: ModuleCommandOutcome::from_wire(row.get::<String>(6)?),
        reason: row.get(7)?,
        result: Some(row.get::<String>(8)?).filter(|result| !result.is_empty()),
        started_at: started_at(&row.get::<String>(9)?),
    })
}

impl Store {
    /// Records the start of a run. A run id already recorded is refused, so a run id never runs twice.
    pub async fn start_module_command_run(&self, r: ModuleCommandRun) -> Result<()> {
        self.0
            .locked(move |files| {
                files.home().exec(
                    "INSERT INTO module_command_runs (profile_id, run_id, module, command, program, caller, started_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)",
                    params![r.profile_id, r.run_id, r.module, r.command, r.program, r.caller, golang::sortable(r.started_at)],
                )?;
                Ok(())
            })
            .await
    }

    pub(crate) async fn module_command_run(
        &self,
        profile: &str,
        run_id: &str,
    ) -> Result<Option<ModuleCommandRun>> {
        let (profile, run_id) = (profile.to_string(), run_id.to_string());
        self.0
            .read(move |files| {
                let query = "SELECT profile_id, run_id, module, command, program, caller, outcome, reason, result, started_at
		FROM module_command_runs WHERE profile_id = ? AND run_id = ?";
                Ok(files.home().one(query, [profile, run_id], run).optional()?)
            })
            .await
    }

    /// Records how a run ended. It ends a run once: a later end changes nothing.
    pub async fn end_module_command_run(
        &self,
        profile: &str,
        run_id: &str,
        outcome: &str,
        reason: &str,
        result: Option<&str>,
        at: SystemTime,
    ) -> Result<()> {
        let (profile, run_id) = (profile.to_string(), run_id.to_string());
        let (outcome, reason) = (outcome.to_string(), reason.to_string());
        let result = result.unwrap_or_default().to_string();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE module_command_runs SET outcome = ?, reason = ?, result = ?, ended_at = ? WHERE profile_id = ? AND run_id = ? AND outcome = ''",
                    params![outcome, reason, result, golang::sortable(at), profile, run_id],
                )?;
                Ok(())
            })
            .await
    }

    /// Makes every run that started before this home and never ended unknown: its program may or may not have acted.
    pub async fn end_running_module_command_runs(
        &self,
        started_before: SystemTime,
        reason: &str,
    ) -> Result<()> {
        let reason = reason.to_string();
        self.0
            .locked(move |files| {
                let at = golang::sortable(started_before);
                files.home().exec(
                    "UPDATE module_command_runs SET outcome = ?, reason = ?, ended_at = ? WHERE outcome = '' AND started_at < ?",
                    params![ModuleCommandOutcome::Unknown.as_str(), reason, at, at],
                )?;
                Ok(())
            })
            .await
    }
}
