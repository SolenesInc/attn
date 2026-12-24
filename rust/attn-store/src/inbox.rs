use attn_foundation::who::Address;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::sql::Sql;

/// The items to one address that stand for the same thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxKey {
    pub to: Address,
    pub kind: String,
    pub key: String,
}

/// Takes back what nobody has read.
pub(crate) fn withdraw_inbox(tx: &Connection, key: &InboxKey) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''",
        params![key.to.to_string(), key.kind, key.key],
    )?;
    Ok(())
}
