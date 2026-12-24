use rusqlite::{Connection, params};

use attn_rt::golang;

use crate::error::Result;
use crate::session_monitor_cost::{
    ON_RUNTIME_COST_CONFLICT, UPSERT_RUNTIME_COST, decode_session_monitor_cost,
    finalize_session_cost,
};
use crate::sql::Sql;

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
