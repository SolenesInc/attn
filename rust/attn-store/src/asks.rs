use attn_foundation::who::Address;
use rusqlite::{Connection, Params};

use crate::error::{Kind, Result, StoreError};
use crate::sql::Sql;

pub(crate) const OPEN_ASK: &str = "answered_at = ''";

/// The ids that a statement with RETURNING id changed.
pub(crate) fn changed_asks(
    tx: &Connection,
    query: &str,
    params: impl Params,
) -> Result<Vec<String>> {
    Ok(tx.column(query, params)?)
}

/// Deletes the asks to the session, and the answered ones that it asked in a bot's chat.
pub(crate) fn close_session_asks(tx: &Connection, session_id: &str) -> Result<Vec<String>> {
    let query = format!(
        "DELETE FROM asks WHERE address = ? OR (session_id = ? AND session_id IN (SELECT session_id FROM bots) AND NOT {OPEN_ASK}) RETURNING id"
    );
    let address = Address::session(session_id).to_string();
    changed_asks(tx, &query, [address.as_str(), session_id])
}

/// For a write that only an open ask lets change a row.
pub(crate) fn expect_open_ask(changed: rusqlite::Result<usize>) -> Result<()> {
    match changed? {
        0 => Err(StoreError::of(Kind::AskNotOpen, "the ask is not open")),
        _ => Ok(()),
    }
}
