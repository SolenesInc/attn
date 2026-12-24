//! Go's internal/store/migration_1795338125260106_name_the_harness_stored_crew_and_the_advisor_run.go.

use rusqlite::Connection;

use crate::documents::read_collection;
use crate::error::Result;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    if let Some(members) = read_collection(tx, "core/crew", "members")? {
        tx.execute_batch(&format!(
            "UPDATE {} SET body = json_set(body, '$.agent', 'claude'), rev = rev + 1
			WHERE TRIM(COALESCE(json_extract(body, '$.agent'), '')) = ''
			AND id NOT IN (SELECT chief_member FROM profiles WHERE chief_member != '')",
            members.table
        ))?;
    }
    tx.execute_batch(
        r#"INSERT INTO settings (key, value) SELECT 'garden.advisor', '{"agent":"codex"}'
		WHERE EXISTS (SELECT 1 FROM document_collections)
		AND NOT EXISTS (SELECT 1 FROM settings WHERE key = 'garden.advisor' AND (copied_from != '' OR TRIM(COALESCE(value, '')) != ''))
		ON CONFLICT (key, copied_from) DO UPDATE SET value = excluded.value"#,
    )?;
    Ok(())
}
