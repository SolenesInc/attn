//! Go's internal/store/migration_1797823533331608_recent_locations_profile_id.go.

use rusqlite::{Connection, params};

use crate::error::Result;
use crate::scan;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let columns = table_columns(tx, "recent_locations")?;
    tx.execute_batch(
        r#"
		CREATE TABLE recent_locations_new (
			profile_id TEXT NOT NULL DEFAULT '',
			host TEXT NOT NULL DEFAULT '',
			path TEXT NOT NULL,
			last_seen TEXT NOT NULL,
			use_count INTEGER NOT NULL DEFAULT 1,
			repo_root TEXT,
			PRIMARY KEY (profile_id, host, path)
		)
	"#,
    )?;
    let quoted = columns
        .iter()
        .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute_batch(&format!(
        "INSERT INTO recent_locations_new ({quoted}) SELECT {quoted} FROM recent_locations"
    ))?;
    tx.execute_batch(r#"DROP TABLE recent_locations"#)?;
    tx.execute_batch(r#"ALTER TABLE recent_locations_new RENAME TO recent_locations"#)?;
    tx.execute_batch(
        r#"CREATE TRIGGER machine_required_recent_locations_insert BEFORE INSERT ON recent_locations WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'recent_locations.host must name a machine'); END"#,
    )?;
    tx.execute_batch(
        r#"CREATE TRIGGER machine_required_recent_locations_update BEFORE UPDATE ON recent_locations WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'recent_locations.host must name a machine'); END"#,
    )?;
    let own = scan::first_row(
        tx,
        r#"SELECT id FROM machines WHERE transport = 'self' LIMIT 1"#,
        [],
        |row| scan::text(row, 0),
    );
    let own = own.ok().flatten().unwrap_or_default();
    tx.execute(
        r#"
		INSERT OR IGNORE INTO recent_locations (profile_id, host, path, last_seen, use_count, repo_root)
		SELECT DISTINCT s.profile_id, rl.host, rl.path, rl.last_seen, rl.use_count, rl.repo_root
		FROM recent_locations rl
		JOIN sessions s ON s.profile_id != ''
		  AND (s.directory = rl.path OR (rl.repo_root IS NOT NULL AND rl.repo_root != '' AND s.directory = rl.repo_root))
		  AND (s.host = rl.host OR (s.host = '' AND rl.host = ?))
		WHERE rl.profile_id = ''
	"#,
        params![own],
    )?;
    tx.execute_batch(
        r#"
		DELETE FROM recent_locations
		WHERE profile_id = ''
		  AND EXISTS (
			SELECT 1 FROM recent_locations owned
			WHERE owned.profile_id != ''
			  AND owned.host = recent_locations.host
			  AND owned.path = recent_locations.path
		  )
	"#,
    )?;
    tx.execute_batch(
        r#"
		UPDATE OR IGNORE recent_locations
		SET profile_id = (SELECT id FROM profiles WHERE deleted_at = '' LIMIT 1)
		WHERE profile_id = ''
		  AND (SELECT COUNT(*) FROM profiles WHERE deleted_at = '') = 1
	"#,
    )?;
    Ok(())
}

fn table_columns(tx: &Connection, table: &str) -> Result<Vec<String>> {
    scan::all_rows(
        tx,
        &[r#"PRAGMA table_info(""#, table, r#"")"#].concat(),
        [],
        |row| Ok(scan::text(row, 1)?.lossy().into_owned()),
    )
}
