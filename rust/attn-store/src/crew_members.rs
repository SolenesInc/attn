use rusqlite::Connection;

use crate::error::{Doing, Result, StoreError};
use crate::sql::Sql;

/// Go's recordMemberSessionTx.
pub(crate) fn record_member_session(tx: &Connection, key: &str, session: &str) -> Result<()> {
    let query = "SELECT member_key FROM sessions WHERE id = ?";
    let stored: String = tx
        .value(query, [session])
        .doing(|| format!("record session {session} for crew member {key}"))?;
    if !stored.is_empty() && stored != key {
        return Err(StoreError::new(format!(
            "session {session} already belongs to crew member {stored}"
        )));
    }
    tx.exec(
        "UPDATE sessions SET member_key = ? WHERE id = ?",
        [key, session],
    )?;
    tx.exec(
        "UPDATE crew_members SET latest_session = ? WHERE member_key = ?",
        [session, key],
    )?;
    Ok(())
}
