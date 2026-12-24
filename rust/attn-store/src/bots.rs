use std::time::SystemTime;

use rusqlite::Connection;

use crate::bot_versions::delete_bot_versions;
use crate::bus;
use crate::error::Result;
use crate::sql::Sql;

/// The bot goes with its session. `fact` tells of it, unless it is empty.
pub(crate) fn remove_session_bot(
    tx: &Connection,
    session_id: &str,
    fact: &str,
    at: SystemTime,
) -> Result<()> {
    delete_bot_versions(tx, "session_id", session_id)?;
    let removed: Vec<String> = tx.column(
        "DELETE FROM bots WHERE session_id = ? RETURNING id",
        [session_id],
    )?;
    bus::append_facts_for_ids(tx, fact, &removed, at)
}
