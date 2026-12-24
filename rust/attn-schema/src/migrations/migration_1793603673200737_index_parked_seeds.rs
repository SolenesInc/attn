//! Go's internal/store/migration_1793603673200737_index_parked_seeds.go.

use rusqlite::Connection;

use crate::documents::collection_table;
use crate::error::Result;
use crate::scan;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(seeds) = collection_table(tx, "core/garden", "seeds")? else {
        return Ok(());
    };
    let index = format!("{seeds}_text");
    let indexed = {
        let mut statement = tx.prepare(r"SELECT count(*) FROM sqlite_master WHERE name = ?")?;
        let mut rows = statement.query([&index])?;
        let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        scan::int(row, 0)?
    };
    if indexed == 0 {
        return Ok(());
    }
    tx.execute_batch(&format!(
        "UPDATE {index} SET fields_json = json_set(fields_json, '$.status', 'parked')
		WHERE json_extract(fields_json, '$.status') = 'dormant'"
    ))?;
    Ok(())
}
