use std::time::SystemTime;

use attn_protocol::{NoticeRun, NoticeRunCost};
use rusqlite::params;

use crate::error::Result;
use crate::model_calls::model_call_time;
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    pub async fn add_notice_run(
        &self,
        profile: &str,
        report_id: &str,
        run: NoticeRun,
    ) -> Result<()> {
        let (profile, report_id) = (profile.to_string(), report_id.to_string());
        self.0
            .locked(move |files| {
                files.home().exec(
                    "INSERT OR IGNORE INTO notice_runs(profile_id, ended_at, session_id, tokens_in, tokens_out, usd, report_id)
		SELECT ?,?,?,?,?,?,? WHERE EXISTS (SELECT 1 FROM profiles WHERE id = ? AND deleted_at = '')",
                    params![
                        profile,
                        run.ended_at,
                        run.session_id.as_str(),
                        run.tokens_in,
                        run.tokens_out,
                        run.usd,
                        report_id,
                        profile
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub(crate) async fn notice_run_cost(
        &self,
        profile: &str,
        since: SystemTime,
    ) -> Result<NoticeRunCost> {
        let profile = profile.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT COUNT(*), COUNT(DISTINCT session_id), COALESCE(SUM(tokens_in), 0), COALESCE(SUM(tokens_out), 0),
		TOTAL(usd), COALESCE(MAX(usd IS NULL), 0) FROM notice_runs WHERE profile_id = ? AND ended_at >= ?";
                let args = [profile, model_call_time(since)];
                Ok(files.home().one(query, args, |row| {
                    Ok(NoticeRunCost {
                        runs: row.get(0)?,
                        agents: row.get(1)?,
                        tokens_in: row.get(2)?,
                        tokens_out: row.get(3)?,
                        cost_usd: row.get(4)?,
                        has_unpriced_usage: row.get(5)?,
                    })
                })?)
            })
            .await
    }

    /// How many runs it removed, of every profile.
    pub async fn prune_notice_runs(&self, before: SystemTime) -> Result<usize> {
        self.0
            .locked(move |files| {
                let query = "DELETE FROM notice_runs WHERE ended_at < ?";
                Ok(files.home().exec(query, [model_call_time(before)])?)
            })
            .await
    }
}
