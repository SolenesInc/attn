use std::time::SystemTime;

use attn_protocol::{ModelCall, ModelCallOutcome, ModelCallUsdSource, TaskCost};
use attn_rt::golang;
use rusqlite::params;

use crate::error::Result;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// A moment as the model calls keep it, to the millisecond.
pub fn model_call_time(at: SystemTime) -> String {
    format!("{}Z", &golang::sortable(at)[..23])
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelCallFilter {
    pub sender: String,
    pub task: String,
    pub since: Option<SystemTime>,
    /// Zero for all.
    pub limit: i64,
}

fn some_text(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

fn model_call(row: &Row) -> rusqlite::Result<ModelCall> {
    let sender: String = row.get(2)?;
    let purpose: String = row.get(3)?;
    let session: String = row.get(4)?;
    let model_ms: i64 = row.get(8)?;
    let cost: f64 = row.get(11)?;
    let usd_source = ModelCallUsdSource::from_wire(row.get::<String>(12)?);
    let sent = !sender.is_empty();
    Ok(ModelCall {
        at: row.get(0)?,
        task: row.get(1)?,
        purpose: sent.then_some(purpose),
        sender: some_text(sender),
        session_id: some_text(session).map(attn_protocol::SessionID::new),
        harness: row.get(5)?,
        model: row.get(6)?,
        took_ms: row.get(7)?,
        model_ms: Some(model_ms).filter(|ms| *ms > 0),
        tokens_in: row.get(9)?,
        tokens_out: row.get(10)?,
        cost_usd: (usd_source != ModelCallUsdSource::Unpriced).then_some(cost),
        usd_source,
        outcome: ModelCallOutcome::from_wire(row.get::<String>(13)?),
    })
}

fn task_cost(row: &Row) -> rusqlite::Result<TaskCost> {
    Ok(TaskCost {
        task: row.get(0)?,
        purpose: some_text(row.get(1)?),
        calls: row.get(2)?,
        tokens_in: row.get(3)?,
        tokens_out: row.get(4)?,
        cost_usd: row.get(5)?,
        has_unpriced_usage: row.get(6)?,
    })
}

impl Store {
    /// False when the report is already there, or the profile is gone.
    pub async fn add_model_call(
        &self,
        profile: &str,
        report_id: &str,
        call: ModelCall,
    ) -> Result<bool> {
        let (profile, report_id) = (profile.to_string(), report_id.to_string());
        self.0
            .locked(move |files| {
                let session = call.session_id.map(|id| id.to_string()).unwrap_or_default();
                let rows = files.home().exec(
                    "INSERT OR IGNORE INTO model_calls(profile_id, at, task, sender, purpose, session_id, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, usd_source, outcome, report_id)
		SELECT ?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,? WHERE EXISTS (SELECT 1 FROM profiles WHERE id = ? AND deleted_at = '')",
                    params![
                        profile,
                        call.at,
                        call.task,
                        call.sender.unwrap_or_default(),
                        call.purpose.unwrap_or_default(),
                        session,
                        call.harness,
                        call.model,
                        call.took_ms,
                        call.model_ms.unwrap_or_default(),
                        call.tokens_in,
                        call.tokens_out,
                        call.cost_usd.unwrap_or_default(),
                        call.usd_source.as_str(),
                        call.outcome.as_str(),
                        report_id,
                        profile
                    ],
                )?;
                Ok(rows > 0)
            })
            .await
    }

    /// The newest first.
    pub(crate) async fn model_calls(
        &self,
        profile: &str,
        filter: ModelCallFilter,
    ) -> Result<Vec<ModelCall>> {
        let profile = profile.to_string();
        let since = filter.since.filter(|at| *at != golang::zero_time());
        let since = since.map(model_call_time).unwrap_or_default();
        let limit = if filter.limit > 0 { filter.limit } else { -1 };
        self.0
            .read(move |files| {
                let query = "SELECT at, task, sender, purpose, session_id, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, usd_source, outcome FROM model_calls
		WHERE profile_id = ? AND (? = '' OR sender = ?) AND (? = '' OR task = ?) AND at >= ? ORDER BY at DESC, id DESC LIMIT ?";
                let args = params![profile, filter.sender, filter.sender, filter.task, filter.task, since, limit];
                Ok(files.home().all(query, args, model_call)?)
            })
            .await
    }

    pub(crate) async fn task_costs(
        &self,
        profile: &str,
        since: SystemTime,
    ) -> Result<Vec<TaskCost>> {
        let profile = profile.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT task, purpose, COUNT(*), SUM(tokens_in), SUM(tokens_out),
		TOTAL(CASE WHEN usd_source != 'unpriced' THEN cost_usd END) AS usd, MAX(usd_source = 'unpriced')
		FROM model_calls WHERE profile_id = ? AND at >= ?
		GROUP BY task, purpose ORDER BY usd DESC, COUNT(*) DESC, task, purpose";
                let args = [profile, model_call_time(since)];
                Ok(files.home().all(query, args, task_cost)?)
            })
            .await
    }

    pub async fn prune_model_calls(&self, before: SystemTime) -> Result<usize> {
        self.0
            .locked(move |files| {
                let query = "DELETE FROM model_calls WHERE at < ?";
                Ok(files.home().exec(query, [model_call_time(before)])?)
            })
            .await
    }
}
