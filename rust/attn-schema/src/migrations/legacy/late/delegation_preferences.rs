//! Go's internal/store/delegation_preferences.go, as far as migration 153.

use rusqlite::Connection;

use crate::error::Result;
use crate::sqlite::table_exists;

pub fn apply_migration_153(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS delegation_preference_revisions (
	revision INTEGER PRIMARY KEY,
	parent INTEGER,
	restores INTEGER,
	config TEXT NOT NULL,
	origin TEXT NOT NULL DEFAULT '',
	message TEXT NOT NULL DEFAULT '',
	created_at TEXT NOT NULL
)",
    )?;
    if !table_exists(conn, "delegation_preferences")? {
        return Ok(());
    }
    conn.execute_batch(
        "
INSERT INTO delegation_preference_revisions (revision, config, created_at)
SELECT MAX(1, COALESCE(CASE WHEN json_valid(config) THEN json_extract(config, '$.revision') END, 1)),
	config, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
FROM delegation_preferences WHERE id = 1;
DROP TABLE delegation_preferences;",
    )?;
    Ok(())
}
