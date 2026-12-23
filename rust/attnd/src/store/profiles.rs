use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::Serialize;

use super::{Result, Store, StoreError};
use crate::layouttree::{self, Node};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    pub current_desktop_id: String,
    pub id: String,
    pub name: String,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pane {
    pub desktop_id: String,
    pub kind: String,
    pub pane_id: String,
    pub runtime_id: String,
    pub session_id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Desktop {
    pub active_pane_id: String,
    pub id: String,
    pub kind: &'static str,
    pub name: String,
    pub order_key: String,
    pub panes: Vec<Pane>,
    pub profile_id: String,
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut_slot: Option<i64>,
    pub tree_json: String,
    #[serde(skip)]
    pub focus_history: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Placed {
    pub desktop_id: String,
    pub pane_id: String,
    pub profile_id: String,
}

fn scan_desktop(row: &Row) -> rusqlite::Result<Desktop> {
    let id: String = row.get(0)?;
    let history: String = row.get(6)?;
    Ok(Desktop {
        shortcut_slot: id
            .rsplit_once("/desktop_")
            .and_then(|(_, slot)| slot.parse().ok()),
        id,
        profile_id: row.get(1)?,
        name: row.get(2)?,
        order_key: row.get(3)?,
        tree_json: row.get(4)?,
        active_pane_id: row.get(5)?,
        focus_history: serde_json::from_str(&history).unwrap_or_default(),
        revision: row.get(7)?,
        kind: "desktop",
        panes: Vec::new(),
    })
}

const DESKTOP_COLUMNS: &str =
    "id, profile_id, name, order_key, tree_json, active_pane_id, focus_history, revision";

fn desktop_panes(tx: &Transaction, desktop_id: &str) -> Result<Vec<Pane>> {
    let mut rows = tx.prepare_cached("SELECT desktop_id, kind, pane_id, runtime_id, session_id, title FROM desktop_panes WHERE desktop_id = ? ORDER BY created_at, pane_id")?;
    let panes = rows
        .query_map([desktop_id], |row| {
            Ok(Pane {
                desktop_id: row.get(0)?,
                kind: row.get(1)?,
                pane_id: row.get(2)?,
                runtime_id: row.get(3)?,
                session_id: row.get(4)?,
                title: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(panes)
}

fn load_desktop(tx: &Transaction, id: &str) -> Result<Desktop> {
    let found = tx
        .query_row(
            &format!("SELECT {DESKTOP_COLUMNS} FROM desktops WHERE id = ?"),
            [id],
            scan_desktop,
        )
        .optional()?;
    let mut desktop =
        found.ok_or_else(|| StoreError::NotFound(format!("desktop {id:?} does not exist")))?;
    desktop.panes = desktop_panes(tx, id)?;
    Ok(desktop)
}

fn load_profile(tx: &Transaction, id: &str) -> Result<Profile> {
    tx.query_row("SELECT current_desktop_id, id, name, revision FROM profiles WHERE id = ? AND deleted_at = ''", [id], scan_profile).optional()?.ok_or_else(|| StoreError::NotFound(format!("profile {id:?} does not exist")))
}

fn scan_profile(row: &Row) -> rusqlite::Result<Profile> {
    Ok(Profile {
        current_desktop_id: row.get(0)?,
        id: row.get(1)?,
        name: row.get(2)?,
        revision: row.get(3)?,
    })
}

fn decode_layout(desktop: &Desktop) -> Result<Node> {
    if desktop.tree_json.is_empty() {
        return Ok(Node::default());
    }
    serde_json::from_str(&desktop.tree_json)
        .map_err(|err| StoreError::Refused(format!("desktop {}: {err}", desktop.id)))
}

/// Go's writeCurrentArrivingArrangement: settle the focus on a live pane, rewrite the pane rows, save the desktop.
fn write_arrangement(
    tx: &Transaction,
    now: &str,
    desktop: &mut Desktop,
    previous: &Node,
    tree: Node,
) -> Result<()> {
    let tree = layouttree::rebalance(tree);
    let live = layouttree::leaf_ids(&tree);
    let before: String = tx.query_row(
        "SELECT active_pane_id FROM desktops WHERE id = ?",
        [&desktop.id],
        |row| row.get(0),
    )?;
    let mut history: Vec<String> = std::iter::once(before.clone())
        .chain(
            desktop
                .focus_history
                .iter()
                .filter(|id| **id != before)
                .cloned(),
        )
        .filter(|id| live.contains(id))
        .collect();
    if !live.contains(&desktop.active_pane_id) {
        let beside = || layouttree::next_in_position(previous, &desktop.active_pane_id, &live);
        desktop.active_pane_id = history.first().cloned().unwrap_or_else(beside);
    }
    history.retain(|id| *id != desktop.active_pane_id);
    if !desktop.active_pane_id.is_empty() {
        history.insert(0, desktop.active_pane_id.clone());
    }
    desktop.focus_history = history;
    let created: std::collections::HashMap<String, String> = tx
        .prepare_cached("SELECT pane_id, created_at FROM desktop_panes WHERE desktop_id = ?")?
        .query_map([&desktop.id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute(
        "DELETE FROM desktop_panes WHERE desktop_id = ?",
        [&desktop.id],
    )?;
    for pane in &desktop.panes {
        tx.prepare_cached("INSERT INTO terminal_bindings (terminal_id, session_id) VALUES (?, ?) ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id")?.execute([&pane.runtime_id, &pane.session_id])?;
        let created_at = created.get(&pane.pane_id).map_or(now, String::as_str);
        tx.prepare_cached("INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, title, status, error, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, 'ready', '', ?, ?)")?
            .execute(params![pane.pane_id, desktop.id, pane.kind, pane.session_id, pane.runtime_id, pane.title, created_at, now])?;
    }
    desktop.tree_json = if layouttree::layout_empty(&tree) {
        String::new()
    } else {
        serde_json::to_string(&tree).map_err(|err| StoreError::Refused(err.to_string()))?
    };
    desktop.revision += 1;
    let history = serde_json::to_string(&desktop.focus_history).unwrap_or_default();
    tx.execute("UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ?, revision = ?, updated_at = ? WHERE id = ?", params![desktop.tree_json, desktop.active_pane_id, history, desktop.revision, now, desktop.id])?;
    Ok(())
}

pub fn remove_session_placement(tx: &Transaction, now: &str, session_id: &str) -> Result<()> {
    let tiles: Vec<(String, String)> = tx
        .prepare("SELECT desktop_id, pane_id FROM desktop_panes WHERE session_id = ?")?
        .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (desktop_id, pane_id) in tiles {
        let mut desktop = load_desktop(tx, &desktop_id)?;
        let previous = decode_layout(&desktop)?;
        desktop.panes.retain(|pane| pane.pane_id != pane_id);
        let tree = layouttree::remove(&previous, &pane_id);
        write_arrangement(tx, now, &mut desktop, &previous, tree)?;
    }
    Ok(())
}

impl Store {
    pub async fn list_profiles(&self) -> Result<Vec<Profile>> {
        self.home
            .read(|tx| {
                let mut rows = tx.prepare_cached("SELECT current_desktop_id, id, name, revision FROM profiles WHERE deleted_at = '' ORDER BY created_at, id")?;
                let profiles = rows.query_map([], scan_profile)?.collect::<rusqlite::Result<_>>()?;
                Ok(profiles)
            })
            .await
    }

    /// The number orders two reads of one profile: Go counts them under the store lock, here the writer thread does.
    pub async fn profile_arrangement_seq(&self, id: &str) -> Result<(Profile, Vec<Desktop>, i64)> {
        let (id, seq) = (id.to_string(), self.profiles_seq.clone());
        self.home
            .write(move |tx| {
                let seq = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                let profile = load_profile(tx, &id)?;
                let mut rows = tx.prepare_cached(&format!("SELECT {DESKTOP_COLUMNS} FROM desktops WHERE profile_id = ? AND kind = 'desktop' ORDER BY order_key, id"))?;
                let mut desktops: Vec<Desktop> = rows.query_map([&id], scan_desktop)?.collect::<rusqlite::Result<_>>()?;
                for desktop in &mut desktops {
                    desktop.panes = desktop_panes(tx, &desktop.id)?;
                }
                Ok((profile, desktops, seq))
            })
            .await
    }

    pub async fn place_launched_session(
        &self,
        session_id: &str,
        terminal_id: &str,
        desktop_id: Option<String>,
        title: String,
    ) -> Result<Placed> {
        let (session_id, terminal_id) = (session_id.to_string(), terminal_id.to_string());
        self.profiles_tx(move |tx, now| {
            let profile_id: String = tx
                .query_row(
                    "SELECT profile_id FROM sessions WHERE id = ? AND closed_at = ''",
                    [&session_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| StoreError::NotFound(format!("session {session_id} is not open")))?;
            let profile = load_profile(tx, &profile_id)?;
            let mut desktop = load_desktop(
                tx,
                desktop_id.as_deref().unwrap_or(&profile.current_desktop_id),
            )?;
            if desktop.profile_id != profile.id {
                return Err(StoreError::Refused(format!(
                    "desktop {} belongs to profile {}, not profile {}",
                    desktop.id, desktop.profile_id, profile.id
                )));
            }
            let previous = decode_layout(&desktop)?;
            let pane_id = format!("pane-{}", uuid::Uuid::new_v4());
            let column = layouttree::default_layout(&pane_id);
            let tree = if layouttree::layout_empty(&previous) {
                column
            } else {
                layouttree::place_column(&previous, "", column).unwrap_or_default()
            };
            desktop.panes.push(Pane {
                desktop_id: desktop.id.clone(),
                kind: "agent".into(),
                pane_id: pane_id.clone(),
                runtime_id: terminal_id,
                session_id,
                title,
            });
            if desktop.active_pane_id.is_empty() {
                desktop.active_pane_id = pane_id.clone();
            }
            write_arrangement(tx, now, &mut desktop, &previous, tree)?;
            Ok(Placed {
                desktop_id: desktop.id,
                pane_id,
                profile_id: profile.id,
            })
        })
        .await
    }
}
