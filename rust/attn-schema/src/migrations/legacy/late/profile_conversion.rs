//! Go's internal/store/profile_conversion.go.

use std::collections::{HashMap, HashSet};

use attn_foundation::rankkey;
use attn_garden::layouttree::{self, Node};
use attn_garden::profilemigration::{self as migration, Manifest};
use attn_garden::profiles::{self, Desktop, Pane};
use attn_rt::golang;
use rusqlite::{Connection, params};

use super::automation_ids_migration::migrate_automation_ids;
use super::desktop_focus::add_desktop_focus_history;
use super::legacy_desktop_writer::write_desktop_arrangement;
use super::profiles::{PaneText, new_profile_entity_id};
use super::{now, query_one, query_row};
use crate::error::{Context, Error, Result};
use crate::go_json::quote_bytes;
use crate::layouttree::decode_layout;
use crate::scan::{self, Text};
use crate::sqlite::{column_exists, table_exists};

pub const PROFILE_CONVERSION_SCHEMA_VERSION: i64 = 159;

const DEFAULT_PROFILE_NAME: &str = "Default";

const PROFILE_STAMPED_TABLES: &[&str] = &[
    "delegation_operations",
    "chief_of_staff_dispatches",
    "automation_definitions",
    "automation_runs",
    "automation_continuity_bindings",
    "workflow_runs",
];

#[derive(Default)]
struct LegacyWorkspace {
    id: Text,
    title: Text,
    directory: Text,
}

struct LegacyLayout {
    active_pane_id: Text,
    layout_json: Text,
}

#[derive(Default)]
struct LegacyPane {
    session_id: Text,
    runtime_id: Text,
    title: Text,
    status: Text,
    error: Text,
    updated_at: Text,
}

#[derive(Default)]
struct LegacySession {
    label: Text,
    closed_at: Text,
}

#[derive(Default)]
struct LegacyInput {
    workspaces: Vec<LegacyWorkspace>,
    layouts: HashMap<Text, LegacyLayout>,
    panes: HashMap<Text, HashMap<Text, LegacyPane>>,
    sessions: HashMap<Text, LegacySession>,
}

#[derive(Default)]
struct ConvertedWorkspaces {
    manifest: Manifest,
    desktops: Vec<Desktop>,
    pane_texts: HashMap<String, PaneText>,
}

#[derive(Clone, PartialEq)]
struct PlacementCandidate {
    workspace: usize,
    pane_id: String,
    session_id: Text,
    updated_at: Text,
}

struct WorkspaceConversion<'a> {
    workspace: &'a LegacyWorkspace,
    tree: Node,
    active: Text,
}

pub fn apply_profile_conversion(conn: &Connection) -> Result<()> {
    let converted = query_row(
        conn,
        "SELECT 1 FROM profile_migration WHERE id = 1",
        [],
        |row| scan::int(row, 0),
    )?;
    if converted.is_some() {
        return Ok(());
    }
    let existing = query_one(conn, "SELECT count(*) FROM profiles", [], |row| {
        scan::int(row, 0)
    })?;
    if existing > 0 {
        return Err(Error::new(format!(
            "the workspace conversion expects no profiles, but {existing} already exist without a recorded conversion"
        )));
    }
    migrate_automation_ids(conn)
        .context(|| "assigning numeric automation identities".to_string())?;
    add_profile_stamp_columns(conn)?;
    add_pane_runtime_column(conn)?;
    add_desktop_focus_history(conn)?;
    let input = read_legacy_workspaces(conn)?;
    let result = convert_legacy_workspaces(
        &input,
        new_profile_entity_id("profile"),
        new_profile_entity_id,
    )?;
    write_profile_conversion(conn, result)
}

fn existing_tables(conn: &Connection, names: &[&'static str]) -> Result<Vec<&'static str>> {
    let mut present = Vec::new();
    for name in names {
        if table_exists(conn, name)? {
            present.push(*name);
        }
    }
    Ok(present)
}

pub fn add_profile_stamp_columns(conn: &Connection) -> Result<()> {
    for table in existing_tables(conn, PROFILE_STAMPED_TABLES)? {
        if column_exists(conn, table, "profile_id")? {
            continue;
        }
        conn.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN profile_id TEXT NOT NULL DEFAULT ''"
        ))
        .context(|| format!("adding profile_id to {table}"))?;
    }
    Ok(())
}

fn read_legacy_workspaces(conn: &Connection) -> Result<LegacyInput> {
    let mut input = LegacyInput::default();
    let present = existing_tables(
        conn,
        &["workspaces", "workspace_layouts", "workspace_layout_panes"],
    )?;
    if present.len() != 3 {
        read_legacy_sessions(conn, &mut input)?;
        return Ok(input);
    }
    let mut statement = conn
        .prepare("SELECT id, title, directory FROM workspaces ORDER BY rank, created_at, id")
        .context(|| "reading legacy workspaces".to_string())?;
    let mut rows = statement.query([])?;
    while let Ok(Some(row)) = rows.next() {
        input.workspaces.push(LegacyWorkspace {
            id: scan::text(row, 0)?,
            title: scan::text(row, 1)?,
            directory: scan::text(row, 2)?,
        });
    }
    let mut statement = conn
        .prepare("SELECT workspace_id, active_pane_id, layout_json FROM workspace_layouts")
        .context(|| "reading legacy workspace layouts".to_string())?;
    let mut rows = statement.query([])?;
    while let Ok(Some(row)) = rows.next() {
        let id = scan::text(row, 0)?;
        let layout = LegacyLayout {
            active_pane_id: scan::text(row, 1)?,
            layout_json: scan::text(row, 2)?,
        };
        input.layouts.insert(id, layout);
    }
    let mut statement = conn
        .prepare("SELECT workspace_id, pane_id, COALESCE(session_id, ''), runtime_id, title, status, error, updated_at FROM workspace_layout_panes")
        .context(|| "reading legacy workspace panes".to_string())?;
    let mut rows = statement.query([])?;
    while let Ok(Some(row)) = rows.next() {
        let workspace_id = scan::text(row, 0)?;
        let pane_id = scan::text(row, 1)?;
        let pane = LegacyPane {
            session_id: scan::text(row, 2)?,
            runtime_id: scan::text(row, 3)?,
            title: scan::text(row, 4)?,
            status: scan::text(row, 5)?,
            error: scan::text(row, 6)?,
            updated_at: scan::text(row, 7)?,
        };
        let panes = input.panes.entry(workspace_id).or_default();
        panes.insert(pane_id, pane);
    }
    read_legacy_sessions(conn, &mut input)?;
    Ok(input)
}

fn read_legacy_sessions(conn: &Connection, input: &mut LegacyInput) -> Result<()> {
    let mut statement = conn
        .prepare("SELECT id, label, closed_at FROM sessions")
        .context(|| "reading sessions".to_string())?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let id = scan::text(row, 0)?;
        let session = LegacySession {
            label: scan::text(row, 1)?,
            closed_at: scan::text(row, 2)?,
        };
        input.sessions.insert(id, session);
    }
    Ok(())
}

/// A string as Go's Marshal writes it, one replacement character for each byte that is not UTF-8.
fn marshaled(text: &Text) -> String {
    golang::tolerant_text(&text.0).into_owned()
}

fn remint_split_ids(tree: &mut Node, new_id: impl Fn(&str) -> String) {
    let mut open = vec![tree];
    while let Some(node) = open.pop() {
        if node.kind == "split" {
            node.split_id = new_id("split");
            open.extend(node.children.iter_mut());
        }
    }
}

fn rename_pane(tree: &mut Node, from: &str, to: &str) {
    let mut open = vec![tree];
    while let Some(node) = open.pop() {
        if node.kind == "pane" && node.pane_id == from {
            node.pane_id = to.to_string();
            continue;
        }
        open.extend(node.children.iter_mut());
    }
}

fn decode_legacy_tree(
    ws: &LegacyWorkspace,
    layout: &LegacyLayout,
    new_id: impl Fn(&str) -> String,
) -> Result<Node> {
    let refused = |what: &str, err: Error| {
        Error::new(format!(
            "legacy workspace {} ({}): {what}{err}",
            ws.id,
            quote_bytes(&ws.title.0)
        ))
    };
    let mut tree = decode_layout(&layout.layout_json.0)
        .map_err(|err| refused("its layout does not decode: ", err))?;
    remint_split_ids(&mut tree, new_id);
    layouttree::validate(&tree).map_err(|err| refused("", Error::new(err.to_string())))?;
    Ok(tree)
}

fn remove_leaf(tree: &mut Node, leaf_id: &str) {
    if let Some(next) = layouttree::remove(tree, leaf_id) {
        *tree = next;
    }
}

impl ConvertedWorkspaces {
    fn drop_pane(&mut self, ws: &LegacyWorkspace, pane_id: &str, session_id: &Text, reason: &str) {
        self.manifest.dropped_panes.push(migration::DroppedPane {
            workspace_id: marshaled(&ws.id),
            pane_id: pane_id.to_string(),
            session_id: marshaled(session_id),
            reason: reason.to_string(),
        });
    }

    fn drop_workspace(&mut self, ws: &LegacyWorkspace, reason: &str) {
        let dropped = migration::DroppedWorkspace {
            workspace_id: marshaled(&ws.id),
            title: marshaled(&ws.title),
            reason: reason.to_string(),
        };
        self.manifest.dropped_workspaces.push(dropped);
    }

    fn retained_agents(
        &mut self,
        input: &LegacyInput,
        ws: &LegacyWorkspace,
        rank: usize,
        tree: &mut Node,
    ) -> Vec<PlacementCandidate> {
        let mut candidates = Vec::new();
        for pane_id in layouttree::pane_ids(tree) {
            let row = input
                .panes
                .get(&ws.id)
                .and_then(|panes| panes.get(&Text::from(pane_id.as_str())));
            let none = LegacyPane::default();
            let pane = row.unwrap_or(&none);
            let session = input.sessions.get(&pane.session_id);
            let reason = match session {
                _ if row.is_none() => Some(migration::DROP_REASON_NO_PANE_ROW),
                None => Some(migration::DROP_REASON_NO_SESSION),
                _ if pane.session_id.is_empty() => Some(migration::DROP_REASON_NO_SESSION),
                Some(session) if !session.closed_at.is_empty() => {
                    Some(migration::DROP_REASON_SESSION_CLOSED)
                }
                Some(_) => None,
            };
            if let Some(reason) = reason {
                self.drop_pane(ws, &pane_id, &pane.session_id, reason);
                remove_leaf(tree, &pane_id);
                continue;
            }
            candidates.push(PlacementCandidate {
                workspace: rank,
                pane_id,
                session_id: pane.session_id.clone(),
                updated_at: pane.updated_at.clone(),
            });
        }
        candidates
    }
}

fn newest_placements(
    candidates: &[PlacementCandidate],
) -> (
    HashMap<&Text, &PlacementCandidate>,
    Vec<&PlacementCandidate>,
) {
    let mut kept: HashMap<&Text, &PlacementCandidate> = HashMap::new();
    for candidate in candidates {
        let current = kept.get(&candidate.session_id);
        if current.is_none_or(|current| candidate.updated_at > current.updated_at) {
            kept.insert(&candidate.session_id, candidate);
        }
    }
    let dropped = candidates
        .iter()
        .filter(|candidate| kept[&candidate.session_id] != *candidate)
        .collect();
    (kept, dropped)
}

fn convert_legacy_workspaces(
    input: &LegacyInput,
    profile_id: String,
    new_id: impl Fn(&str) -> String + Copy,
) -> Result<ConvertedWorkspaces> {
    let mut result = ConvertedWorkspaces::default();
    result.manifest.profile_id = profile_id;
    let mut retained = Vec::new();
    let mut candidates = Vec::new();
    for (rank, ws) in input.workspaces.iter().enumerate() {
        let Some(layout) = input.layouts.get(&ws.id) else {
            result.drop_workspace(ws, migration::DROP_REASON_EMPTY);
            continue;
        };
        let mut tree = decode_legacy_tree(ws, layout, new_id)?;
        candidates.extend(result.retained_agents(input, ws, rank, &mut tree));
        retained.push(WorkspaceConversion {
            workspace: ws,
            tree,
            active: layout.active_pane_id.clone(),
        });
    }
    let (kept, dropped) = newest_placements(&candidates);
    for candidate in dropped {
        let winner = kept[&candidate.session_id];
        let workspace = &input.workspaces[candidate.workspace];
        result
            .manifest
            .dropped_placements
            .push(migration::DroppedPlacement {
                session_id: marshaled(&candidate.session_id),
                workspace_id: marshaled(&workspace.id),
                pane_id: candidate.pane_id.clone(),
                kept_workspace_id: marshaled(&input.workspaces[winner.workspace].id),
                kept_pane_id: winner.pane_id.clone(),
            });
        for conversion in &mut retained {
            if conversion.workspace.id == workspace.id {
                remove_leaf(&mut conversion.tree, &candidate.pane_id);
            }
        }
    }
    build_desktops(result, input, retained, new_id)
}

fn build_desktops(
    mut result: ConvertedWorkspaces,
    input: &LegacyInput,
    retained: Vec<WorkspaceConversion<'_>>,
    new_id: impl Fn(&str) -> String,
) -> Result<ConvertedWorkspaces> {
    let mut used_pane_ids = HashSet::new();
    let mut placed = HashSet::new();
    let last_slot = usize::try_from(profiles::LAST_SHORTCUT_SLOT).unwrap_or_default();
    for conversion in retained {
        let ws = conversion.workspace;
        if layouttree::pane_ids(&conversion.tree).is_empty() {
            let reason = match layouttree::tile_ids(&conversion.tree).is_empty() {
                true => migration::DROP_REASON_EMPTY,
                false => migration::DROP_REASON_DOCUMENT_ONLY,
            };
            result.drop_workspace(ws, reason);
            continue;
        }
        let mut slot = 0;
        if result.desktops.len() < last_slot {
            slot = i64::try_from(result.desktops.len() + 1).unwrap_or_default();
        }
        let mut id = new_id("desktop");
        if slot != 0 {
            id = profiles::numbered_desktop_id(&result.manifest.profile_id, slot);
        }
        let mut desktop = Desktop {
            id,
            shortcut_slot: slot,
            active_pane_id: golang::tolerant_text(&conversion.active.0).into_owned(),
            revision: 1,
            ..Desktop::default()
        };
        let legacy_ids = layouttree::pane_ids(&conversion.tree);
        desktop.tree = conversion.tree;
        for legacy_id in legacy_ids {
            let pane = &input.panes[&ws.id][&Text::from(legacy_id.as_str())];
            let mut pane_id = legacy_id.clone();
            if used_pane_ids.contains(&pane_id) {
                pane_id = new_id("pane");
                rename_pane(&mut desktop.tree, &legacy_id, &pane_id);
                if desktop.active_pane_id == legacy_id {
                    desktop.active_pane_id.clone_from(&pane_id);
                }
                result.manifest.renamed_panes.push(migration::RenamedPane {
                    workspace_id: marshaled(&ws.id),
                    from: legacy_id,
                    to: pane_id.clone(),
                });
            }
            used_pane_ids.insert(pane_id.clone());
            placed.insert(pane.session_id.clone());
            let (row, text) = legacy_desktop_pane(
                &desktop.id,
                &pane_id,
                pane,
                &input.sessions[&pane.session_id],
            );
            desktop.panes.push(row);
            result.pane_texts.insert(pane_id, text);
        }
        desktop = profiles::settle(desktop);
        profiles::check_desktop(&desktop).map_err(|err| {
            Error::new(format!(
                "legacy workspace {} ({}) does not convert to a valid desktop: {}",
                ws.id,
                quote_bytes(&ws.title.0),
                err.message
            ))
        })?;
        let mut leaf_ids = layouttree::pane_ids(&desktop.tree);
        leaf_ids.extend(layouttree::tile_ids(&desktop.tree));
        result.manifest.groups.push(migration::Group {
            id: marshaled(&ws.id),
            title: marshaled(&ws.title),
            directory: marshaled(&ws.directory),
            desktop_id: desktop.id.clone(),
            shortcut_slot: slot,
            leaf_ids,
        });
        result.desktops.push(desktop);
    }
    let mut unplaced: Vec<&Text> = input
        .sessions
        .iter()
        .filter(|(id, session)| session.closed_at.is_empty() && !placed.contains(*id))
        .map(|(id, _)| id)
        .collect();
    unplaced.sort();
    result.manifest.unplaced_sessions = unplaced.into_iter().map(marshaled).collect();
    if result.desktops.is_empty() {
        let slot = profiles::FIRST_SHORTCUT_SLOT;
        result.desktops.push(Desktop {
            id: profiles::numbered_desktop_id(&result.manifest.profile_id, slot),
            shortcut_slot: slot,
            revision: 1,
            ..Desktop::default()
        });
    }
    Ok(result)
}

fn trim_space(text: &[u8]) -> &[u8] {
    let first = text.utf8_chunks().next().map_or("", |chunk| chunk.valid());
    let start = first.len() - first.trim_start().len();
    let last = text.utf8_chunks().last();
    let end = last
        .filter(|chunk| chunk.invalid().is_empty())
        .map_or(0, |chunk| {
            chunk.valid().len() - chunk.valid().trim_end().len()
        });
    text.get(start..text.len() - end).unwrap_or_default()
}

fn legacy_desktop_pane(
    desktop_id: &str,
    pane_id: &str,
    pane: &LegacyPane,
    session: &LegacySession,
) -> (Pane, PaneText) {
    let mut title = trim_space(&session.label.0);
    if title.is_empty() {
        title = trim_space(&pane.title.0);
    }
    let status = [
        profiles::PANE_STATUS_SPAWNING,
        profiles::PANE_STATUS_READY,
        profiles::PANE_STATUS_FAILED,
    ]
    .into_iter()
    .find(|status| pane.status == *status)
    .unwrap_or(profiles::PANE_STATUS_READY);
    let runtime_id = match pane.runtime_id.is_empty() {
        true => &pane.session_id,
        false => &pane.runtime_id,
    };
    let text = PaneText {
        session_id: pane.session_id.clone(),
        runtime_id: runtime_id.clone(),
        title: Text(title.to_vec()),
        error: pane.error.clone(),
    };
    let row = Pane {
        pane_id: pane_id.to_string(),
        desktop_id: desktop_id.to_string(),
        kind: profiles::PANE_KIND_AGENT.to_string(),
        session_id: marshaled(&text.session_id),
        runtime_id: marshaled(&text.runtime_id),
        title: marshaled(&text.title),
        status: status.to_string(),
        error: marshaled(&text.error),
    };
    (row, text)
}

fn write_profile_conversion(conn: &Connection, mut result: ConvertedWorkspaces) -> Result<()> {
    let now = golang::sortable(now());
    let profile_id = result.manifest.profile_id.clone();
    conn.execute(
        "
		INSERT INTO profiles (id, name, current_desktop_id, last_used_at, revision, created_at, deleted_at)
		VALUES (?, ?, ?, '', 1, ?, '')",
        params![profile_id, DEFAULT_PROFILE_NAME, result.desktops[0].id, now],
    )
    .context(|| "creating the Default profile".to_string())?;
    conn.execute("UPDATE sessions SET profile_id = ?", [&profile_id])
        .context(|| "stamping sessions with the Default profile".to_string())?;
    for table in existing_tables(conn, PROFILE_STAMPED_TABLES)? {
        conn.execute(&format!("UPDATE {table} SET profile_id = ?"), [&profile_id])
            .context(|| format!("stamping {table} with the Default profile"))?;
    }
    let order_keys = rankkey::seed(result.desktops.len());
    for (desktop, order_key) in result.desktops.iter_mut().zip(order_keys) {
        desktop.profile_id.clone_from(&profile_id);
        desktop.order_key = order_key;
        conn.execute(
            "
			INSERT INTO desktops (id, profile_id, name, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
			VALUES (?, ?, '', ?, '', '', 1, ?, ?)",
            params![desktop.id, profile_id, desktop.order_key, now, now],
        )
        .context(|| format!("creating desktop for slot {}", desktop.shortcut_slot))?;
        desktop.revision = 0;
        write_desktop_arrangement(conn, &now, desktop, &result.pane_texts)
            .context(|| format!("writing the converted desktop {}", desktop.id))?;
    }
    record_profile_conversion(conn, &result.manifest)
}

fn record_profile_conversion(conn: &Connection, manifest: &Manifest) -> Result<()> {
    let (mut phase, mut draft) = (migration::PHASE_COMPLETE, String::new());
    if !manifest.groups.is_empty() {
        phase = migration::PHASE_PLACEMENT_REQUIRED;
        draft = migration::encode_plan(&migration::initial_plan(manifest)).map_err(Error::new)?;
    }
    let mut encoded = migration::encode_manifest(manifest).map_err(Error::new)?;
    if manifest.groups.is_empty() {
        encoded = encoded.replacen(r#""groups":[]"#, r#""groups":null"#, 1);
    }
    conn.execute(
        "
		INSERT INTO profile_migration (id, schema_version, phase, revision, imported_groups, draft)
		VALUES (1, ?, ?, 1, ?, ?)",
        params![PROFILE_CONVERSION_SCHEMA_VERSION, phase, encoded, draft],
    )?;
    Ok(())
}

pub fn add_pane_runtime_column(conn: &Connection) -> Result<()> {
    if column_exists(conn, "desktop_panes", "runtime_id")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE desktop_panes ADD COLUMN runtime_id TEXT NOT NULL DEFAULT ''")?;
    conn.execute_batch("UPDATE desktop_panes SET runtime_id = session_id WHERE runtime_id = ''")?;
    Ok(())
}
