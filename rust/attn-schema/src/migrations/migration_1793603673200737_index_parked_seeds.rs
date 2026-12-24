//! Go's internal/store/migration_1793603673200737_index_parked_seeds.go.

use rusqlite::Connection;

use crate::documents::collection_table;
use crate::error::Result;
use crate::sqlite::object_exists;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(seeds) = collection_table(tx, "core/garden", "seeds")? else {
        return Ok(());
    };
    let index = format!("{seeds}_text");
    if !object_exists(tx, &index)? {
        return Ok(());
    }
    tx.execute_batch(&format!(
        "UPDATE {index} SET fields_json = json_set(fields_json, '$.status', 'parked')
		WHERE json_extract(fields_json, '$.status') = 'dormant'"
    ))?;
    Ok(())
}
