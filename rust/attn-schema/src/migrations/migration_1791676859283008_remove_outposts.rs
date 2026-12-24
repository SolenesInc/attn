//! Go's internal/store/migration_1791676859283008_remove_outposts.go.

use rusqlite::Connection;

use crate::documents::collection_table;
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch("DROP TABLE endpoints")?;
    let Some(dispatches) = collection_table(tx, "core/garden", "dispatches")? else {
        return Ok(());
    };
    tx.execute_batch(&format!(
        "UPDATE {dispatches} SET body=json_remove(body, '$.cwd', '$.repository_root', '$.repository_subdir', '$.branch', '$.resume') WHERE json_extract(body, '$.host_kind')='remote'"
    ))?;
    tx.execute_batch(&format!(
        "UPDATE {dispatches} SET body=json_remove(body, '$.host_kind', '$.endpoint_id') WHERE json_type(body, '$.host_kind') IS NOT NULL OR json_type(body, '$.endpoint_id') IS NOT NULL"
    ))?;
    Ok(())
}
