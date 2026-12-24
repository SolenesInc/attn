//! Go's internal/store/migration_1793828999085389_move_seed_reminders_out_of_seed_documents.go.

use rusqlite::Connection;

use crate::documents::collection_table;
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch(
        r"CREATE TABLE seed_reminders (
		seed_id TEXT PRIMARY KEY,
		remind_at INTEGER NOT NULL,
		reminder TEXT NOT NULL
	)",
    )?;
    let Some(seeds) = collection_table(tx, "core/garden", "seeds")? else {
        return Ok(());
    };
    tx.execute_batch(&format!(
        "INSERT INTO seed_reminders (seed_id, remind_at, reminder)
		SELECT id, json_extract(body, '$.remind_at'), json_extract(body, '$.reminder') FROM {seeds}
		WHERE json_extract(body, '$.reminder') IS NOT NULL"
    ))?;
    tx.execute_batch(&format!(
        "UPDATE {seeds} SET body = json_remove(body, '$.reminder', '$.remind_at'), rev = rev + 1
		WHERE json_extract(body, '$.reminder') IS NOT NULL"
    ))?;
    Ok(())
}
