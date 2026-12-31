use std::collections::HashSet;

use attn_foundation::rankkey;
use attn_garden::layouttree;
use attn_garden::profiles::{
    self, DESKTOP_KIND_HOME, Desktop, FIRST_SHORTCUT_SLOT, LAST_SHORTCUT_SLOT, Pane, Profile,
};
use attn_protocol::{ProfileErrorCode, ProfileID};
use attn_rt::gojson;
use attn_rt::golang::{self, quote};
use rusqlite::{Connection, OptionalExtension, params};

use super::{new_profile_entity_id, refused};
use crate::error::Result;
use crate::sql::{Row, Sql};

const PROFILE_COLUMNS: &str =
    "id, name, current_desktop_id, last_used_at, revision, deleted_at, chief_session_id";

fn profile(row: &Row) -> rusqlite::Result<Profile> {
    Ok(Profile {
        id: row.scalar(0)?,
        name: row.get(1)?,
        current_desktop_id: row.get(2)?,
        last_used_at: row.get(3)?,
        revision: row.get(4)?,
        deleted_at: row.get(5)?,
        chief_session_id: row.scalar(6)?,
    })
}

pub(super) fn profiles(conn: &Connection, which: &str, order: &str) -> Result<Vec<Profile>> {
    let query = format!("SELECT {PROFILE_COLUMNS} FROM profiles{which} ORDER BY {order}");
    Ok(conn.all(&query, [], profile)?)
}

pub(crate) fn load_profile(conn: &Connection, id: &str) -> Result<Profile> {
    let query = format!("SELECT {PROFILE_COLUMNS} FROM profiles WHERE id = ?");
    conn.one(&query, [id], profile).optional()?.ok_or_else(|| {
        refused(
            ProfileErrorCode::NotFound,
            format!("profile {} does not exist", quote(id)),
        )
    })
}

pub(crate) fn load_live_profile(conn: &Connection, id: &str) -> Result<Profile> {
    let profile = load_profile(conn, id)?;
    if profile.deleted() {
        return Err(refused(
            ProfileErrorCode::ProfileDeleted,
            format!(
                "profile {} ({}) was deleted at {}",
                quote(&profile.name),
                profile.id,
                profile.deleted_at
            ),
        ));
    }
    Ok(profile)
}

pub(crate) fn write_profile(tx: &Connection, profile: &mut Profile) -> Result<()> {
    profile.revision += 1;
    tx.exec(
        "UPDATE profiles SET name = ?, current_desktop_id = ?, revision = ? WHERE id = ?",
        params![
            profile.name,
            profile.current_desktop_id,
            profile.revision,
            profile.id.as_str()
        ],
    )?;
    Ok(())
}

const DESKTOP_COLUMNS: &str = "id, profile_id, name, order_key, tree_json, active_pane_id, focus_history, revision, kind, narrowest_cols";

struct DesktopRow {
    desktop: Desktop,
    tree_json: String,
    focus_history: String,
}

fn desktop_row(row: &Row) -> rusqlite::Result<DesktopRow> {
    let id: String = row.get(0)?;
    Ok(DesktopRow {
        desktop: Desktop {
            shortcut_slot: profiles::desktop_slot(&id),
            id,
            profile_id: row.scalar(1)?,
            name: row.get(2)?,
            order_key: row.get(3)?,
            active_pane_id: row.get(5)?,
            revision: row.get(7)?,
            kind: row.get(8)?,
            narrowest_cols: row.get(9)?,
            ..Desktop::default()
        },
        tree_json: row.get(4)?,
        focus_history: row.get(6)?,
    })
}

impl DesktopRow {
    fn decode(self) -> Result<Desktop> {
        let mut desktop = self.desktop;
        let undecoded = |what: &str, err: String| {
            let reason = format!(
                "desktop {} has a stored {what} that does not decode: {err}",
                desktop.id
            );
            refused(ProfileErrorCode::Invalid, reason)
        };
        let tree = layouttree::decode_layout(&self.tree_json);
        let tree = tree.map_err(|err| undecoded("tree", err))?;
        let history = gojson::parse::<Option<Vec<String>>>(self.focus_history.as_bytes());
        let history = history.map_err(|err| undecoded("focus history", err.to_string()))?;
        (desktop.tree, desktop.focus_history) = (tree, history.unwrap_or_default());
        Ok(desktop)
    }
}

/// The desktop as its own row has it, without its panes.
pub(super) fn desktop_without_panes(conn: &Connection, id: &str) -> Result<Desktop> {
    let query = format!("SELECT {DESKTOP_COLUMNS} FROM desktops WHERE id = ?");
    conn.one(&query, [id], desktop_row)?.decode()
}

fn desktop_panes(conn: &Connection, desktop_id: &str) -> Result<Vec<Pane>> {
    let pane = |row: &Row| {
        Ok(Pane {
            pane_id: row.get(0)?,
            desktop_id: row.get(1)?,
            kind: row.get(2)?,
            session_id: row.scalar(3)?,
            runtime_id: row.get(4)?,
            title: row.get(5)?,
            status: row.get(6)?,
            error: row.get(7)?,
        })
    };
    let query = "SELECT pane_id, desktop_id, kind, session_id, runtime_id, title, status, error
		FROM desktop_panes WHERE desktop_id = ? ORDER BY created_at, pane_id";
    Ok(conn.all(query, [desktop_id], pane)?)
}

/// Not whether it is ephemeral, which `load_desktop_ephemeral` reads.
pub(crate) fn load_desktop(conn: &Connection, id: &str) -> Result<Desktop> {
    let query = format!("SELECT {DESKTOP_COLUMNS} FROM desktops WHERE id = ?");
    let Some(found) = conn.one(&query, [id], desktop_row).optional()? else {
        let reason = format!("desktop {} does not exist", quote(id));
        return Err(refused(ProfileErrorCode::NotFound, reason));
    };
    let mut desktop = found.decode()?;
    desktop.panes = desktop_panes(conn, id)?;
    Ok(desktop)
}

/// In their order, and each as `load_desktop` has it.
pub(crate) fn profile_desktops(conn: &Connection, profile_id: &str) -> Result<Vec<Desktop>> {
    let query = format!(
        "SELECT {DESKTOP_COLUMNS} FROM desktops WHERE profile_id = ? ORDER BY order_key, id"
    );
    let rows = conn.all(&query, [profile_id], desktop_row)?;
    let desktops: Result<Vec<Desktop>> = rows.into_iter().map(DesktopRow::decode).collect();
    let mut desktops = desktops?;
    for desktop in &mut desktops {
        desktop.panes = desktop_panes(conn, &desktop.id)?;
    }
    Ok(desktops)
}

/// A desktop without a slot goes last, and one with a slot after those of lower slots.
fn new_order_key(desktops: &[Desktop], slot: i64) -> Result<String> {
    let mut position = desktops.len();
    if slot > 0 {
        let home_is_first = desktops
            .first()
            .is_some_and(|first| first.kind == DESKTOP_KIND_HOME);
        position = usize::from(home_is_first);
        let mut lower_slot = 0;
        for (at, desktop) in desktops.iter().enumerate() {
            if desktop.shortcut_slot > lower_slot && desktop.shortcut_slot < slot {
                lower_slot = desktop.shortcut_slot;
                position = at + 1;
            }
        }
    }
    let (before, after) = desktops.split_at(position);
    let previous = before.last().map_or("", |desktop| &desktop.order_key);
    let mut later = after.iter().map(|desktop| desktop.order_key.as_str());
    let next = later.find(|key| *key > previous).unwrap_or_default();
    Ok(rankkey::between(previous, next)?)
}

pub(crate) fn insert_desktop(
    tx: &Connection,
    now: &str,
    profile_id: &str,
    name: &str,
    slot: i64,
) -> Result<Desktop> {
    profiles::validate_shortcut_slot(slot)?;
    let order_key = new_order_key(&profile_desktops(tx, profile_id)?, slot)?;
    ensure_shortcut_slot_free(tx, profile_id, slot)?;
    let desktop = Desktop {
        id: new_desktop_id(profile_id, slot),
        profile_id: ProfileID::new(profile_id),
        name: name.trim().into(),
        shortcut_slot: slot,
        order_key,
        revision: 1,
        ..Desktop::default()
    };
    tx.exec(
        "INSERT INTO desktops (id, profile_id, name, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
		VALUES (?, ?, ?, ?, '', '', 1, ?, ?)",
        params![desktop.id, profile_id, desktop.name, desktop.order_key, now, now],
    )?;
    Ok(desktop)
}

pub(crate) fn new_desktop_id(profile_id: &str, slot: i64) -> String {
    match slot {
        0 => new_profile_entity_id("desktop"),
        _ => profiles::numbered_desktop_id(profile_id, slot),
    }
}

fn ensure_shortcut_slot_free(tx: &Connection, profile_id: &str, slot: i64) -> Result<()> {
    if slot == 0 {
        return Ok(());
    }
    let holder = profiles::numbered_desktop_id(profile_id, slot);
    let taken: Option<i64> = tx
        .value("SELECT 1 FROM desktops WHERE id = ?", [&holder])
        .optional()?;
    if taken.is_some() {
        let reason =
            format!("shortcut slot {slot} of profile {profile_id} is held by desktop {holder}");
        return Err(refused(ProfileErrorCode::SlotTaken, reason));
    }
    Ok(())
}

/// 0 when every slot is taken.
pub(super) fn lowest_free_shortcut_slot(tx: &Connection, profile_id: &str) -> Result<i64> {
    let ids: Vec<String> =
        tx.column("SELECT id FROM desktops WHERE profile_id = ?", [profile_id])?;
    let taken: HashSet<i64> = ids.iter().map(|id| profiles::desktop_slot(id)).collect();
    let mut slots = FIRST_SHORTCUT_SLOT..=LAST_SHORTCUT_SLOT;
    Ok(slots.find(|slot| !taken.contains(slot)).unwrap_or(0))
}

pub(super) fn save_desktop(tx: &Connection, now: &str, desktop: &mut Desktop) -> Result<()> {
    let tree_json = match layouttree::layout_empty(&desktop.tree) {
        true => String::new(),
        false => layouttree::encode_layout(&desktop.tree)?,
    };
    let focus_history = golang::json(&desktop.focus_history)?;
    desktop.revision += 1;
    tx.exec(
        "UPDATE desktops SET name = ?, order_key = ?, tree_json = ?, active_pane_id = ?, focus_history = ?, revision = ?, updated_at = ?
		WHERE id = ?",
        params![
            desktop.name,
            desktop.order_key,
            tree_json,
            desktop.active_pane_id,
            focus_history,
            desktop.revision,
            now,
            desktop.id
        ],
    )?;
    Ok(())
}

pub(crate) fn delete_desktop(tx: &Connection, id: &str) -> Result<()> {
    tx.exec("DELETE FROM desktop_panes WHERE desktop_id = ?", [id])?;
    tx.exec("DELETE FROM desktops WHERE id = ?", [id])?;
    Ok(())
}
