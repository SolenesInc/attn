use attn_garden::inbox::NOTICE;
use rusqlite::Connection;

use crate::error::Result;
use crate::sql::Sql;

/// Takes back what nobody has read about the pull request.
pub(crate) fn clear_unread_pull_request_items(
    tx: &Connection,
    address: &str,
    pr_id: &str,
) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items
		WHERE address=? AND kind=? AND source_id=? AND read_at=''",
        [address, NOTICE, pr_id],
    )?;
    Ok(())
}
