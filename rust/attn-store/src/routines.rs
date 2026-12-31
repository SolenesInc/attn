use std::time::SystemTime;

use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{ToSql, params};

use crate::automations::{
    AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY, AUTOMATION_RUN_COLUMNS,
    AUTOMATION_RUN_STATE_CANCELLED, AutomationDefinition, AutomationRun, definitions_where, run,
};
use crate::bus;
use crate::error::Result;
use crate::sql::Sql;
use crate::store::Store;

/// A chat that a routine of a bot started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutineChat {
    pub session: SessionID,
    pub routine: i64,
    pub name: String,
    pub bot: String,
    pub profile_id: String,
    pub removed: bool,
}

/// Times of a routine in a row at which its last run still went on, so that no run started.
#[derive(Debug, Clone)]
pub struct SkippedRuns {
    pub newest: AutomationRun,
    pub count: i64,
    /// How many runs that were not cancelled are newer.
    pub below: usize,
}

impl Store {
    async fn routine_chats_where(
        &self,
        filter: &'static str,
        args: Vec<Box<dyn ToSql + Send>>,
    ) -> Result<Vec<RoutineChat>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "
		SELECT r.session_id,d.id,d.name,json_extract(d.spec_json,'$.bot'),d.profile_id,d.deleted_at<>''
		FROM automation_runs r JOIN automation_definitions d ON d.id=r.definition_id
		WHERE json_extract(d.spec_json,'$.bot')<>'' AND {filter}"
                );
                let args = rusqlite::params_from_iter(&args);
                Ok(files.home().all(&query, args, |row| {
                    Ok(RoutineChat {
                        session: row.scalar(0)?,
                        routine: row.get(1)?,
                        name: row.get(2)?,
                        bot: row.get(3)?,
                        profile_id: row.get(4)?,
                        removed: row.get(5)?,
                    })
                })?)
            })
            .await
    }

    /// The routine's chats that are open, in every profile.
    pub async fn routine_chats(&self) -> Result<Vec<RoutineChat>> {
        let filter = "r.id IN (
		SELECT (SELECT id FROM automation_runs WHERE session_id=sessions.id ORDER BY created_at DESC,id DESC LIMIT 1)
		FROM sessions WHERE closed_at='')";
        self.routine_chats_where(filter, Vec::new()).await
    }

    /// Every chat that a routine started, open or closed, in every profile.
    pub async fn every_routine_chat(&self) -> Result<Vec<RoutineChat>> {
        let filter = "r.id IN (
		SELECT max(id) FROM automation_runs WHERE session_id<>'' GROUP BY session_id)";
        self.routine_chats_where(filter, Vec::new()).await
    }

    pub async fn routine_chat_of_session(
        &self,
        session: &SessionID,
    ) -> Result<Option<RoutineChat>> {
        if session.is_empty() {
            return Ok(None);
        }
        let filter = "r.session_id=? ORDER BY r.created_at DESC,r.id DESC LIMIT 1";
        let chats = self.routine_chats_where(filter, vec![Box::new(session.to_string())]);
        Ok(chats.await?.into_iter().next())
    }

    /// The routine's newest chat.
    pub async fn routine_chat_of(&self, routine: i64) -> Result<Option<RoutineChat>> {
        let filter =
            "r.definition_id=? AND r.session_id<>'' ORDER BY r.created_at DESC,r.id DESC LIMIT 1";
        let chats = self.routine_chats_where(filter, vec![Box::new(routine)]);
        Ok(chats.await?.into_iter().next())
    }

    /// The live routines of a bot.
    pub async fn routines(&self, bot_id: &str) -> Result<Vec<AutomationDefinition>> {
        let bot_id = bot_id.to_string();
        self.0
            .read(move |files| {
                let filter = "deleted_at='' AND json_extract(spec_json,'$.bot')=? ORDER BY name COLLATE NOCASE,id";
                Ok(definitions_where(files.home(), filter, [bot_id])?)
            })
            .await
    }

    /// The newest runs that were not cancelled.
    pub async fn routine_runs(&self, routine: i64, limit: i64) -> Result<Vec<AutomationRun>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {AUTOMATION_RUN_COLUMNS} FROM automation_runs
		WHERE definition_id=? AND state<>? ORDER BY created_at DESC,rowid DESC LIMIT ?"
                );
                let args = params![routine, AUTOMATION_RUN_STATE_CANCELLED, limit];
                Ok(files.home().all(&query, args, run)?)
            })
            .await
    }

    /// The skipped times among the newest `limit` runs that were not cancelled, newest first.
    pub async fn skipped_routine_runs(&self, routine: i64, limit: i64) -> Result<Vec<SkippedRuns>> {
        self.0
            .read(move |files| {
                let columns = AUTOMATION_RUN_COLUMNS;
                let query = format!(
                    "
		WITH lines AS (
			SELECT r.id AS run, r.state<>?1 AS ran, sum(r.state<>?1) OVER newest AS below, row_number() OVER newest AS place
			FROM automation_runs r JOIN automation_occurrences o ON o.id=r.occurrence_id
			WHERE r.definition_id=?2 AND (r.state<>?1 OR r.cancel_reason=?3 AND o.provider='schedule')
			WINDOW newest AS (ORDER BY r.created_at DESC,r.rowid DESC)
		), skipped AS (
			SELECT run, below, count(*) AS times, min(place) AS place FROM lines
			WHERE NOT ran AND below<?4 GROUP BY below
		)
		SELECT {columns},times,below FROM skipped JOIN automation_runs ON id=run ORDER BY place"
                );
                let args = params![
                    AUTOMATION_RUN_STATE_CANCELLED,
                    routine,
                    AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY,
                    limit
                ];
                let after = AUTOMATION_RUN_COLUMNS.split(',').count();
                Ok(files.home().all(&query, args, |row| {
                    let below: i64 = row.get(after + 1)?;
                    Ok(SkippedRuns {
                        newest: run(row)?,
                        count: row.get(after)?,
                        below: usize::try_from(below).unwrap_or_default(),
                    })
                })?)
            })
            .await
    }

    pub async fn set_automation_run_session(
        &self,
        id: &str,
        session: &SessionID,
        now: SystemTime,
    ) -> Result<()> {
        let (id, session) = (id.to_string(), session.to_string());
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE automation_runs SET session_id=?,updated_at=? WHERE id=?",
                    params![session, golang::rfc3339(now), id],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn set_automation_run_outcome(
        &self,
        id: &str,
        outcome: &str,
        line: &str,
        ended_at: SystemTime,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let [id, outcome, line] = [id, outcome, line].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                tx.exec(
                    "UPDATE automation_runs SET outcome=?,line=?,ended_at=?,updated_at=? WHERE id=?",
                    params![outcome, line, golang::sortable(ended_at), golang::rfc3339(now), id],
                )?;
                bus::append(&tx, &facts, now)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }
}
