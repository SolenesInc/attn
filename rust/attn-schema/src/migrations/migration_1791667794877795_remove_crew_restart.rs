//! Go's internal/store/migration_1791667794877795_remove_crew_restart.go.

use rusqlite::Connection;

use crate::documents::{collection_id, table_name};
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    if let Some(id) = collection_id(tx, "core/crew", "restart_requests")? {
        tx.execute_batch(&format!("DROP TABLE {}", table_name(id)))?;
        tx.execute("DELETE FROM document_collections WHERE id=?", [id])?;
    }
    if let Some(id) = collection_id(tx, "core/crew", "members")? {
        tx.execute_batch(&format!(
            "UPDATE {} SET body=json_remove(body, '$.restart') WHERE json_type(body, '$.restart') IS NOT NULL",
            table_name(id)
        ))?;
    }
    tx.execute_batch(
        "DELETE FROM inbox_items WHERE kind='notice' AND coalesce_key GLOB 'crew-restart-*'",
    )?;
    Ok(())
}
