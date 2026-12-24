use rusqlite::{Connection, params};

use attn_rt::golang;

use crate::error::Result;
use crate::session_monitor_cost::{
    ON_RUNTIME_COST_CONFLICT, UPSERT_RUNTIME_COST, decode_session_monitor_cost,
    finalize_session_cost,
};
use crate::sql::Sql;

/// Go's ErrSessionClosed.
pub(crate) const SESSION_CLOSED: &str = "session is closed";

/// When a session was used last, which orders the ledger.
pub(crate) const LEDGER_AT: &str = "CASE WHEN closed_at <> '' THEN closed_at ELSE last_seen END";

pub(crate) fn session_closed_in(conn: &Connection, id: &str) -> bool {
    let query = "SELECT closed_at FROM sessions WHERE id = ?";
    conn.value(query, [id])
        .is_ok_and(|closed_at: String| !closed_at.is_empty())
}

pub(crate) fn finalize_session_cost_in(tx: &Connection, id: &str) -> Result<()> {
    let raw: String = tx.value(
        "SELECT session_cost_json FROM sessions_with_runtime AS sessions WHERE id = ?",
        [id],
    )?;
    let mut state = decode_session_monitor_cost(&raw)?;
    if finalize_session_cost(&mut state) {
        tx.exec(
            &format!("{UPSERT_RUNTIME_COST}{ON_RUNTIME_COST_CONFLICT}"),
            params![id, golang::json(&state)?, id],
        )?;
    }
    Ok(())
}
