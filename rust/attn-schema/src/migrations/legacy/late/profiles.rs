//! What the legacy migrations need of Go's internal/store/profiles.go.

use std::collections::HashMap;

use attn_garden::layouttree::{self, Node};
use attn_garden::profiles::{self, Desktop, Pane};
use attn_rt::golang;
use rusqlite::{Connection, Row, params};
use uuid::Uuid;

use super::go_json;
use super::{int64, query_one, query_row};
use crate::error::{Error, Result};
use crate::scan::{self, Text};

/// What Go holds in a pane's strings, which need not be UTF-8.
#[derive(Clone, Default)]
pub struct PaneText {
    pub session_id: Text,
    pub runtime_id: Text,
    pub title: Text,
    pub error: Text,
}

pub fn new_profile_entity_id(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4())
}

const DESKTOP_COLUMNS: &str =
    "id, profile_id, name, order_key, tree_json, active_pane_id, focus_history, revision";

struct DesktopRow {
    texts: [Text; 7],
    revision: i64,
}

fn desktop_columns(row: &Row<'_>) -> Result<DesktopRow> {
    let mut texts: [Text; 7] = Default::default();
    for (column, text) in texts.iter_mut().enumerate() {
        *text = scan::text(row, column)?;
    }
    Ok(DesktopRow {
        texts,
        revision: int64(row, 7)?,
    })
}

/// Go's DecodeLayout, with its words for what is not JSON.
pub fn decode_layout(json: &[u8]) -> std::result::Result<Node, String> {
    let text = golang::tolerant_text(json);
    if !text.trim().is_empty() {
        go_json::parse(json)?;
    }
    layouttree::decode_layout(&text)
}

fn scan_desktop_row(row: DesktopRow) -> Result<Desktop> {
    let [id, profile_id, name, order_key, tree, active, focus] = row.texts;
    let id = id.into_string();
    let invalid = |what: &str, err: String| {
        let message = format!("desktop {id} has a stored {what} that does not decode: {err}");
        Error::new(message)
    };
    let tree = decode_layout(&tree.0).map_err(|err| invalid("tree", err))?;
    let focus_history = go_json::string_list(&focus.0)
        .map_err(|err| invalid("focus history", err))?
        .unwrap_or_default();
    Ok(Desktop {
        shortcut_slot: profiles::desktop_slot(&id),
        profile_id: profile_id.into_string(),
        name: name.into_string(),
        order_key: order_key.into_string(),
        active_pane_id: active.into_string(),
        revision: row.revision,
        tree,
        focus_history,
        id,
        ..Desktop::default()
    })
}

pub fn load_desktop_row(conn: &Connection, id: &str) -> Result<Desktop> {
    let sql = format!("SELECT {DESKTOP_COLUMNS} FROM desktops WHERE id = ?");
    scan_desktop_row(query_one(conn, &sql, [id], desktop_columns)?)
}

fn load_desktop_panes(conn: &Connection, desktop_id: &str) -> Result<Vec<Pane>> {
    let mut statement = conn.prepare(
        "
		SELECT pane_id, desktop_id, kind, session_id, runtime_id, title, status, error
		FROM desktop_panes WHERE desktop_id = ? ORDER BY created_at, pane_id",
    )?;
    let mut rows = statement.query([desktop_id])?;
    let mut panes = Vec::new();
    while let Some(row) = rows.next()? {
        let text = |column| scan::text(row, column).map(Text::into_string);
        panes.push(Pane {
            pane_id: text(0)?,
            desktop_id: text(1)?,
            kind: text(2)?,
            session_id: text(3)?,
            runtime_id: text(4)?,
            title: text(5)?,
            status: text(6)?,
            error: text(7)?,
        });
    }
    Ok(panes)
}

pub fn list_desktops(conn: &Connection, profile_id: &str) -> Result<Vec<Desktop>> {
    let sql = format!(
        "SELECT {DESKTOP_COLUMNS} FROM desktops WHERE profile_id = ? ORDER BY order_key, id"
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query([profile_id])?;
    let mut desktops = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        desktops.push(scan_desktop_row(desktop_columns(row)?)?);
    }
    for desktop in &mut desktops {
        desktop.panes = load_desktop_panes(conn, &desktop.id)?;
    }
    Ok(desktops)
}

pub fn save_desktop(conn: &Connection, now: &str, desktop: &mut Desktop) -> Result<()> {
    let mut tree_json = String::new();
    if !layouttree::layout_empty(&desktop.tree) {
        tree_json = layouttree::encode_layout(&desktop.tree).map_err(Error::new)?;
    }
    let focus_json =
        golang::json(&desktop.focus_history).map_err(|err| Error::new(err.to_string()))?;
    desktop.revision += 1;
    conn.execute(
        "
		UPDATE desktops SET name = ?, order_key = ?, tree_json = ?, active_pane_id = ?, focus_history = ?, revision = ?, updated_at = ?
		WHERE id = ?",
        params![
            desktop.name,
            desktop.order_key,
            tree_json,
            desktop.active_pane_id,
            focus_json,
            desktop.revision,
            now,
            desktop.id
        ],
    )?;
    Ok(())
}

fn pane_persisted(
    conn: &Connection,
    desktop_id: &str,
    pane_id: &str,
    session_id: &Text,
) -> Result<bool> {
    let count = query_one(
        conn,
        "SELECT count(*) FROM desktop_panes WHERE pane_id = ? AND session_id = ? AND desktop_id = ?",
        params![pane_id, session_id, desktop_id],
        |row| scan::int(row, 0),
    )?;
    Ok(count == 1)
}

fn check_pane_session(
    conn: &Connection,
    desktop: &Desktop,
    pane_id: &str,
    session_id: &Text,
    persisted: bool,
) -> Result<bool> {
    let found = query_row(
        conn,
        "SELECT profile_id, closed_at FROM sessions WHERE id = ?",
        [session_id],
        |row| Ok((scan::text(row, 0)?, scan::text(row, 1)?)),
    )?;
    let Some((profile_id, closed_at)) = found else {
        if persisted {
            return Ok(false);
        }
        return Err(Error::new(format!(
            "pane {pane_id} names session {session_id}, which does not exist"
        )));
    };
    if !closed_at.is_empty() && !persisted {
        return Err(Error::new(format!(
            "pane {pane_id} names session {session_id}, which closed at {closed_at}"
        )));
    }
    if profile_id != desktop.profile_id.as_str() {
        return Err(Error::new(format!(
            "session {session_id} belongs to profile {}, desktop {} belongs to profile {}; a layout write cannot change membership",
            go_json::quote_bytes(&profile_id.0),
            desktop.id,
            golang::quote(&desktop.profile_id)
        )));
    }
    Ok(true)
}

fn check_tile_id(conn: &Connection, desktop: &Desktop, pane_id: &str) -> Result<()> {
    let holder = query_row(
        conn,
        "SELECT desktop_id FROM desktop_panes WHERE pane_id = ?",
        [pane_id],
        |row| scan::text(row, 0),
    )?;
    if let Some(holder) = holder.filter(|holder| *holder != desktop.id.as_str()) {
        return Err(Error::new(format!(
            "pane id {pane_id} is already used on desktop {holder}"
        )));
    }
    Ok(())
}

fn refuse_second_tile(
    conn: &Connection,
    desktop: &Desktop,
    values: &HashMap<String, PaneText>,
    pane_id: &str,
) -> Result<()> {
    let session_id = &values[pane_id].session_id;
    for other in &desktop.panes {
        if other.pane_id != pane_id && values[&other.pane_id].session_id == *session_id {
            return Err(Error::new(format!(
                "desktop {}: session {session_id} is placed in tiles {} and {pane_id}",
                desktop.id, other.pane_id
            )));
        }
    }
    let held = query_row(
        conn,
        "SELECT desktop_id, pane_id FROM desktop_panes WHERE session_id = ? AND desktop_id != ? LIMIT 1",
        params![session_id, desktop.id],
        |row| Ok((scan::text(row, 0)?, scan::text(row, 1)?)),
    )?;
    if let Some((holder_desktop, holder_tile)) = held {
        return Err(Error::new(format!(
            "session {session_id} is already placed in tile {holder_tile} of desktop {holder_desktop}"
        )));
    }
    Ok(())
}

pub fn check_pane_membership(
    conn: &Connection,
    desktop: &Desktop,
    values: &HashMap<String, PaneText>,
) -> Result<()> {
    for pane in &desktop.panes {
        let id = &pane.pane_id;
        let session_id = &values[id].session_id;
        let persisted = pane_persisted(conn, &desktop.id, id, session_id)?;
        if !check_pane_session(conn, desktop, id, session_id, persisted)? {
            continue;
        }
        check_tile_id(conn, desktop, id)?;
        if persisted {
            continue;
        }
        refuse_second_tile(conn, desktop, values, id)?;
    }
    Ok(())
}

pub fn pane_creation_times(conn: &Connection, desktop_id: &str) -> Result<HashMap<Text, Text>> {
    let mut statement =
        conn.prepare("SELECT pane_id, created_at FROM desktop_panes WHERE desktop_id = ?")?;
    let mut rows = statement.query([desktop_id])?;
    let mut created_at = HashMap::new();
    while let Some(row) = rows.next()? {
        created_at.insert(scan::text(row, 0)?, scan::text(row, 1)?);
    }
    Ok(created_at)
}
