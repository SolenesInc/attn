use std::collections::HashMap;

use attn_garden::layouttree;
use attn_garden::profiles::{
    self, Code, Desktop, PANE_KIND_AGENT, PANE_STATUS_READY, Pane, recent_then_position,
};
use attn_rt::golang::quote;
use rusqlite::{Connection, OptionalExtension, params};

use super::rows::{desktop_without_panes, save_desktop};
use super::{Arranging, load_desktop, load_live_profile, refused};
use crate::error::{Result, StoreError};
use crate::home_desktop::HOME_UNLISTED;
use crate::launch_desktops::bind_terminal;
use crate::sql::Sql;
use crate::store::Store;

fn pane_persisted(tx: &Connection, desktop_id: &str, pane: &Pane) -> Result<bool> {
    let count: i64 = tx.value(
        "SELECT count(*) FROM desktop_panes WHERE pane_id = ? AND session_id = ? AND desktop_id = ?",
        [&pane.pane_id, &pane.session_id, desktop_id],
    )?;
    Ok(count == 1)
}

/// False for a session that is gone while its pane is still stored.
fn check_pane_session(
    tx: &Connection,
    desktop: &Desktop,
    pane: &Pane,
    persisted: bool,
) -> Result<bool> {
    let (pane_id, session_id) = (&pane.pane_id, &pane.session_id);
    let found: Option<(String, String)> = tx
        .one(
            "SELECT profile_id, closed_at FROM sessions WHERE id = ?",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((profile_id, closed_at)) = found else {
        if persisted {
            return Ok(false);
        }
        let reason = format!("pane {pane_id} names session {session_id}, which does not exist");
        return Err(refused(Code::NotFound, reason));
    };
    if !closed_at.is_empty() && !persisted {
        let reason =
            format!("pane {pane_id} names session {session_id}, which closed at {closed_at}");
        return Err(refused(Code::SessionClosed, reason));
    }
    if profile_id != desktop.profile_id {
        let reason = format!(
            "session {session_id} belongs to profile {}, desktop {} belongs to profile {}; a layout write cannot change membership",
            quote(&profile_id),
            desktop.id,
            quote(&desktop.profile_id)
        );
        return Err(refused(Code::CrossProfile, reason));
    }
    Ok(true)
}

fn check_tile_id(tx: &Connection, desktop: &Desktop, pane: &Pane) -> Result<()> {
    let holder: Option<String> = tx
        .value(
            "SELECT desktop_id FROM desktop_panes WHERE pane_id = ?",
            [&pane.pane_id],
        )
        .optional()?;
    match holder.filter(|holder| *holder != desktop.id) {
        Some(holder) => Err(refused(
            Code::Invalid,
            format!(
                "pane id {} is already used on desktop {holder}",
                pane.pane_id
            ),
        )),
        None => Ok(()),
    }
}

fn refuse_second_tile(tx: &Connection, desktop: &Desktop, pane: &Pane) -> Result<()> {
    let session_id = &pane.session_id;
    let mut others = desktop.panes.iter();
    let beside =
        others.find(|other| other.pane_id != pane.pane_id && other.session_id == *session_id);
    if let Some(other) = beside {
        let reason = format!(
            "desktop {}: session {session_id} is placed in tiles {} and {}",
            desktop.id, other.pane_id, pane.pane_id
        );
        return Err(refused(Code::AlreadyPlaced, reason));
    }
    let held: Option<(String, String)> = tx
        .one(
            "SELECT desktop_id, pane_id FROM desktop_panes WHERE session_id = ? AND desktop_id != ? LIMIT 1",
            [session_id, &desktop.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((holder, tile)) = held {
        let reason =
            format!("session {session_id} is already placed in tile {tile} of desktop {holder}");
        return Err(refused(Code::AlreadyPlaced, reason));
    }
    Ok(())
}

fn check_pane_membership(
    tx: &Connection,
    desktop: &Desktop,
    arriving: &HashMap<String, String>,
) -> Result<()> {
    for pane in &desktop.panes {
        let persisted = pane_persisted(tx, &desktop.id, pane)?;
        if !check_pane_session(tx, desktop, pane, persisted)? {
            continue;
        }
        check_tile_id(tx, desktop, pane)?;
        if !persisted && !arriving.contains_key(&pane.pane_id) {
            refuse_second_tile(tx, desktop, pane)?;
        }
    }
    Ok(())
}

pub(crate) fn pane_creation_times(
    tx: &Connection,
    desktop_id: &str,
) -> Result<HashMap<String, String>> {
    let query = "SELECT pane_id, created_at FROM desktop_panes WHERE desktop_id = ?";
    let times = tx.all(query, [desktop_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(times.into_iter().collect())
}

fn insert_panes(
    tx: &Connection,
    now: &str,
    desktop: &Desktop,
    created_at: &HashMap<String, String>,
) -> Result<()> {
    for pane in &desktop.panes {
        let at = created_at.get(&pane.pane_id).map(String::as_str);
        let at = at.filter(|at| !at.is_empty()).unwrap_or(now);
        if pane.kind == PANE_KIND_AGENT && !pane.runtime_id.is_empty() {
            bind_terminal(tx, &pane.runtime_id, &pane.session_id)?;
        }
        tx.exec(
            "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, title, status, error, created_at, updated_at)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                pane.pane_id,
                desktop.id,
                pane.kind,
                pane.session_id,
                pane.runtime_id,
                pane.title,
                pane.status,
                pane.error,
                at,
                now
            ],
        )?;
    }
    Ok(())
}

/// Go's writeCurrentArrivingArrangement: settles the desktop, checks it, and writes it with its panes. `arriving` are the
/// panes that may show a session a second time, with when they were made.
pub(crate) fn write_arrangement(
    tx: &Connection,
    now: &str,
    mut desktop: Desktop,
    arriving: &HashMap<String, String>,
) -> Result<Desktop> {
    layouttree::validate(&desktop.tree)
        .map_err(|err| refused(Code::Invalid, format!("desktop {}: {err}", desktop.id)))?;
    let mut previous = desktop_without_panes(tx, &desktop.id)?;
    let previous_tree = std::mem::take(&mut previous.tree);
    let active = previous.active_pane_id.clone();
    desktop.focus_history = profiles::focus(previous, &active).focus_history;
    let mut desktop = profiles::settle_after(desktop, &previous_tree, recent_then_position);
    for pane in &mut desktop.panes {
        pane.desktop_id.clone_from(&desktop.id);
        if pane.status.is_empty() {
            pane.status = PANE_STATUS_READY.into();
        }
    }
    profiles::check_desktop(&desktop)?;
    check_pane_membership(tx, &desktop, arriving)?;
    let mut created_at = pane_creation_times(tx, &desktop.id)?;
    created_at.extend(arriving.clone());
    tx.exec(
        "DELETE FROM desktop_panes WHERE desktop_id = ?",
        [&desktop.id],
    )?;
    insert_panes(tx, now, &desktop, &created_at)?;
    save_desktop(tx, now, &mut desktop)?;
    Ok(desktop)
}

/// Go's writeCurrentDesktopArrangement of what `edit` makes of the desktop. Its name, slot and place in the order stay.
pub(crate) fn checked_edit(
    at: &Arranging,
    id: &str,
    edit: impl FnOnce(Desktop) -> Result<Desktop>,
) -> Result<Desktop> {
    let current = load_desktop(at.tx, id)?;
    load_live_profile(at.tx, &current.profile_id)?;
    let edited = edit(current.clone())?;
    let adds = |leaf: &String| !layouttree::has_leaf(&current.tree, leaf);
    if at.store.unlisted_home(&current) && layouttree::leaf_ids(&edited.tree).iter().any(adds) {
        return Err(refused(Code::Invalid, HOME_UNLISTED));
    }
    let edited = Desktop {
        id: current.id,
        profile_id: current.profile_id,
        revision: current.revision,
        name: current.name,
        shortcut_slot: current.shortcut_slot,
        order_key: current.order_key,
        ..edited
    };
    write_arrangement(at.tx, at.now, edited, &HashMap::new())
}

impl Store {
    /// `edit` runs on the writer's thread under the store's lock, so it may only work with what it holds.
    pub async fn edit_desktop_arrangement<E: Into<StoreError>>(
        &self,
        id: &str,
        edit: impl FnOnce(Desktop) -> std::result::Result<Desktop, E> + Send + 'static,
    ) -> Result<Desktop> {
        let id = id.to_string();
        let change = move |at: &Arranging| {
            checked_edit(at, &id, |desktop| edit(desktop).map_err(Into::into))
        };
        self.0.profiles_tx(change).await
    }
}
