//! Go's internal/store/launch_desktops.go, as far as migration 167.

use rusqlite::Connection;

use super::profile_conversion;
use super::sqlite::{MIGRATION_167_SQL, add_missing_columns};
use crate::error::Result;
use crate::sqlite::column_exists;

pub fn apply_migration_167(conn: &Connection) -> Result<()> {
    profile_conversion::add_profile_stamp_columns(conn)?;
    if !column_exists(conn, "sessions", "last_desktop_id")? {
        conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN last_desktop_id TEXT NOT NULL DEFAULT ''",
        )?;
        conn.execute_batch(
            "UPDATE sessions SET last_desktop_id = COALESCE((SELECT desktop_id FROM desktop_panes WHERE session_id = sessions.id), '')",
        )?;
    }
    add_missing_columns(
        conn,
        "desktops",
        &[("empty_since", "TEXT NOT NULL DEFAULT ''")],
    )?;
    add_missing_columns(
        conn,
        "profile_migration",
        &[("launch_review_complete", "INTEGER NOT NULL DEFAULT 0")],
    )?;
    Ok(conn.execute_batch(MIGRATION_167_SQL)?)
}
