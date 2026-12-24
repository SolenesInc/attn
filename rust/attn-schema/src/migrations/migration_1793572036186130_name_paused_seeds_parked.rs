//! Go's internal/store/migration_1793572036186130_name_paused_seeds_parked.go.

use rusqlite::Connection;

use crate::documents::collection_table;
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(seeds) = collection_table(tx, "core/garden", "seeds")? else {
        return Ok(());
    };
    tx.execute_batch(&format!(
        "UPDATE {seeds} SET body = json_set(body, '$.status', 'parked'), rev = rev + 1
		WHERE json_extract(body, '$.status') = 'dormant'"
    ))?;
    Ok(())
}
