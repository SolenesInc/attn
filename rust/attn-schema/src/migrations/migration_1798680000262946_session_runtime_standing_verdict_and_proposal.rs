//! Go's internal/store/migration_1798680000262946_session_runtime_standing_verdict_and_proposal.go.

use rusqlite::Connection;
use serde::Serialize;

use crate::error::{Error, Result};
use crate::scan;

#[derive(Serialize)]
struct BackfilledStandingVerdict<'a> {
    claim: &'static str,
    observed_at: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    reply_at: &'a str,
    turn_applied: bool,
    applied_at: &'a str,
}

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch(
        "ALTER TABLE session_runtime ADD COLUMN standing_verdict TEXT NOT NULL DEFAULT '';
         ALTER TABLE session_runtime ADD COLUMN proposal TEXT NOT NULL DEFAULT '';",
    )?;
    backfill_standing_verdicts(tx)
}

pub(crate) fn backfill_standing_verdicts(tx: &Connection) -> Result<()> {
    let mut statement = tx.prepare(
        "SELECT r.session_id, r.state_since, COALESCE(r.judged_through, '')
         FROM session_runtime r
         JOIN sessions s ON s.id = r.session_id
         WHERE r.standing_verdict = ''
           AND r.state = 'waiting_input'
           AND s.closed_at = ''
           AND s.kind = 'terminal'
           AND r.failure = ''
           AND r.agent_driver_run_id = ''
           AND r.state_since != ''
           AND (s.transcript_path != '' OR r.conversation_transcript_path != '' OR r.judged_through != '')",
    )?;
    let mut rows = statement.query([])?;
    let mut candidates: Vec<(String, String, String)> = Vec::new();
    while let Some(row) = rows.next()? {
        candidates.push((
            scan::text(row, 0)?.into_string(),
            scan::text(row, 1)?.into_string(),
            scan::text(row, 2)?.into_string(),
        ));
    }
    drop(rows);
    drop(statement);

    let mut update = tx.prepare(
        "UPDATE session_runtime SET standing_verdict = ?1 WHERE session_id = ?2 AND standing_verdict = ''",
    )?;
    for (session_id, state_since, judged_through) in candidates {
        let encoded = serde_json::to_string(&BackfilledStandingVerdict {
            claim: "waiting",
            observed_at: &state_since,
            reply_at: &judged_through,
            turn_applied: true,
            applied_at: &state_since,
        })
        .map_err(|err| Error::new(format!("marshal standing_verdict for {session_id}: {err}")))?;
        update.execute([encoded.as_str(), session_id.as_str()])?;
    }
    Ok(())
}
