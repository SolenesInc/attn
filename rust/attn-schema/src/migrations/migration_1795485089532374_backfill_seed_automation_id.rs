//! Go's internal/store/migration_1795485089532374_backfill_seed_automation_id.go.

use rusqlite::Connection;

use crate::documents::read_collection;
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(seeds) = read_collection(tx, "core/garden", "seeds")?.map(|found| found.table) else {
        return Ok(());
    };
    tx.execute_batch(
        &[
            r#"UPDATE "#,
            &seeds,
            r#"
		SET body = json_set(body, '$.automation_id', COALESCE(
			(SELECT r.definition_id FROM automation_runs r WHERE r.seed_id = "#,
            &seeds,
            r#".id AND r.seed_id != '' ORDER BY r.created_at DESC, r.id DESC LIMIT 1),
			(SELECT b.definition_id FROM automation_continuity_bindings b WHERE b.seed_id = "#,
            &seeds,
            r#".id AND b.seed_id != '' ORDER BY b.created_at DESC, b.id DESC LIMIT 1)
		)),
		rev = rev + 1
		WHERE (json_extract(body, '$.automation_id') IS NULL OR json_extract(body, '$.automation_id') = 0)
		  AND (
			EXISTS (SELECT 1 FROM automation_runs r WHERE r.seed_id = "#,
            &seeds,
            r#".id AND r.seed_id != '')
			OR EXISTS (SELECT 1 FROM automation_continuity_bindings b WHERE b.seed_id = "#,
            &seeds,
            r#".id AND b.seed_id != '')
		  )"#,
        ]
        .concat(),
    )?;
    Ok(())
}
