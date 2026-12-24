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

/// For a write that only an open ask lets change a row.
pub(crate) fn expect_open_ask(changed: rusqlite::Result<usize>) -> Result<()> {
    match changed? {
        0 => Err(StoreError::of(Kind::AskNotOpen, "the ask is not open")),
        _ => Ok(()),
    }
}
