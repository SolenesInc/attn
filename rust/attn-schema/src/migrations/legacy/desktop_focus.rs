//! Go's internal/store/desktop_focus.go.

use rusqlite::Connection;

use crate::error::Result;
use crate::sqlite::column_exists;

pub fn add_desktop_focus_history(conn: &Connection) -> Result<()> {
    if column_exists(conn, "desktops", "focus_history")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE desktops ADD COLUMN focus_history TEXT NOT NULL DEFAULT '[]'")?;
    conn.execute_batch(
        "UPDATE desktops SET focus_history = json_array(active_pane_id) WHERE active_pane_id != ''",
    )?;
    Ok(())
}
