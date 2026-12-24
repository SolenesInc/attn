//! What migrations need of Go's internal/store/home_desktop.go.

use attn_foundation::rankkey;
use attn_garden::layouttree::encode_layout;
use attn_garden::profiles::home_tree;
use rusqlite::{Connection, params};

use crate::error::{Error, Result};
use crate::scan::{self, Text};

fn desktop_kinds_stored(conn: &Connection) -> Result<bool> {
    let stored = scan::first_row(
        conn,
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('desktops') WHERE name = 'kind')",
        [],
        |row| scan::boolean(row, 0),
    )?;
    Ok(stored.unwrap_or_default())
}

/// Go's insertHomeDesktop.
pub(crate) fn insert_home_desktop(conn: &Connection, now: &str, profile_id: &Text) -> Result<()> {
    if !desktop_kinds_stored(conn)? {
        return Ok(());
    }
    let first = scan::first_row(
        conn,
        "SELECT COALESCE(MIN(order_key), '') FROM desktops WHERE profile_id = ?",
        params![profile_id],
        |row| scan::text(row, 0),
    )?
    .unwrap_or_default();
    let order_key = rankkey::between("", &first.lossy()).map_err(Error::new)?;
    if !first.is_empty() && order_key.as_bytes() >= &first.0[..] {
        return Err(Error::new(format!("no order key sorts before {first}")));
    }
    let tree = encode_layout(&home_tree()).map_err(Error::new)?;
    let mut id = profile_id.clone();
    id.0.extend_from_slice(b"/home");
    conn.execute(
        r#"
		INSERT INTO desktops (id, profile_id, name, kind, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
		VALUES (?, ?, '', 'home', ?, ?, '', 1, ?, ?)"#,
        params![id, profile_id, order_key, tree, now, now],
    )?;
    Ok(())
}
