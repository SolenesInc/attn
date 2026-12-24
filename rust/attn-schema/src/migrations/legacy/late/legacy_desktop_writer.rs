//! Go's internal/store/legacy_desktop_writer.go.

use std::collections::HashMap;

use attn_foundation::setting;
use attn_garden::layouttree::{self, Node};
use attn_garden::profiles::{self, Desktop};
use attn_rt::golang::text::equal_fold;
use rusqlite::{Connection, params};

use super::profiles::{
    PaneText, check_pane_membership, load_desktop_row, pane_creation_times, save_desktop,
};
use super::query_row;
use crate::error::{Error, Result};
use crate::scan::{self, Text};

pub fn write_desktop_arrangement(
    conn: &Connection,
    now: &str,
    desktop: &mut Desktop,
    values: &HashMap<String, PaneText>,
) -> Result<()> {
    layouttree::validate(&desktop.tree)
        .map_err(|err| Error::new(format!("desktop {}: {err}", desktop.id)))?;
    let previous = load_desktop_row(conn, &desktop.id)?;
    let active = previous.active_pane_id.clone();
    desktop.focus_history = profiles::focus(previous.clone(), &active).focus_history;
    settle_for_write(conn, desktop, &previous.tree)?;
    profiles::check_desktop(desktop).map_err(|err| Error::new(err.message))?;
    check_pane_membership(conn, desktop, values)?;
    let created_at = pane_creation_times(conn, &desktop.id)?;
    conn.execute(
        "DELETE FROM desktop_panes WHERE desktop_id = ?",
        [&desktop.id],
    )?;
    insert_desktop_panes(conn, now, desktop, values, &created_at)?;
    save_desktop(conn, now, desktop)
}

fn insert_desktop_panes(
    conn: &Connection,
    now: &str,
    desktop: &Desktop,
    values: &HashMap<String, PaneText>,
    created_at: &HashMap<Text, Text>,
) -> Result<()> {
    let now = Text::from(now);
    for pane in &desktop.panes {
        let at = created_at.get(&Text::from(pane.pane_id.as_str()));
        let at = at.filter(|at| !at.is_empty()).unwrap_or(&now);
        let text = &values[&pane.pane_id];
        conn.execute(
            "
			INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, title, status, error, created_at, updated_at)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                pane.pane_id,
                desktop.id,
                pane.kind,
                text.session_id,
                text.runtime_id,
                text.title,
                pane.status,
                text.error,
                at,
                now
            ],
        )?;
    }
    Ok(())
}

fn shelf_layout_value(value: &str) -> bool {
    equal_fold(value.trim(), "true")
}

fn shelf_layout_on(conn: &Connection) -> Result<bool> {
    let value = query_row(
        conn,
        "SELECT value FROM settings WHERE key = ?",
        [setting::RETIRED_SHELF_LAYOUT_ENABLED],
        |row| scan::text(row, 0),
    )?;
    Ok(shelf_layout_value(&value.unwrap_or_default().lossy()))
}

fn settle_for_write(conn: &Connection, desktop: &mut Desktop, previous_tree: &Node) -> Result<()> {
    let shelf = shelf_layout_on(conn)?;
    let taken = std::mem::take(desktop);
    *desktop = match shelf {
        true => profiles::settle_after(taken, previous_tree, layouttree::next_in_position),
        false => profiles::settle_after(taken, previous_tree, profiles::recent_then_left),
    };
    for pane in &mut desktop.panes {
        pane.desktop_id.clone_from(&desktop.id);
        if pane.status.is_empty() {
            pane.status = profiles::PANE_STATUS_READY.to_string();
        }
    }
    Ok(())
}
