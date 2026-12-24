//! Go's internal/store/migration_1795819946755585_home_desktop.go.

use attn_rt::golang::sortable;
use rusqlite::Connection;

use crate::error::Result;
use crate::home_desktop::insert_home_desktop;
use crate::scan;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch(r#"ALTER TABLE desktops ADD COLUMN kind TEXT NOT NULL DEFAULT 'desktop' CHECK (kind IN ('desktop', 'home'))"#)?;
    tx.execute_batch(
        r#"CREATE UNIQUE INDEX desktops_one_home ON desktops(profile_id) WHERE kind = 'home'"#,
    )?;
    let ids = scan::all_rows(
        tx,
        r#"SELECT id FROM profiles WHERE deleted_at = '' ORDER BY id"#,
        [],
        |row| scan::text(row, 0),
    )?;
    let now = sortable(attn_rt::clock::process().wall());
    for id in ids {
        insert_home_desktop(tx, &now, &id)?;
    }
    Ok(())
}
