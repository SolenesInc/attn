//! Go's internal/store/migration_1795466678307445_backfill_dispatch_machine.go.

use rusqlite::Connection;

use crate::documents::read_collection;
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(dispatches) =
        read_collection(tx, "core/garden", "dispatches")?.map(|found| found.table)
    else {
        return Ok(());
    };
    tx.execute_batch(
        &[
            r#"UPDATE "#,
            &dispatches,
            r#"
		SET body = json_set(body, '$.machine', (
			SELECT CASE WHEN s.copied_from != '' THEN '' ELSE s.host END
			FROM sessions s
			WHERE s.id = "#,
            &dispatches,
            r#".id
		)),
		rev = rev + 1
		WHERE json_extract(body, '$.machine') IS NULL
		  AND EXISTS (SELECT 1 FROM sessions s WHERE s.id = "#,
            &dispatches,
            r#".id)"#,
        ]
        .concat(),
    )?;
    Ok(())
}
