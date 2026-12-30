use std::collections::HashMap;

use attn_garden::layouttree::markdown_tile_id;
use attn_rt::golang;
use attn_rt::golang::text::equal_fold;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::documents::read_collection;
use crate::error::{Context, Error, Result};
use crate::go_json::{self, Id, Json, Numbers, Target};
use crate::scan::{self, Text};

const HOST_TABLES: [&str; 5] = [
    "recent_locations",
    "file_activity",
    "markdown_annotation_drafts",
    "code_nav_setups",
    "repository_choices",
];

const SETTING_KEY_PREFIXES: [&str; 3] = [
    "new_session_yolo_",
    "code_review_setup_offer_",
    "new_session_destination_",
];

const DOC_KEY_COLUMNS: [(&str, &str); 4] = [
    ("live_docs", "path"),
    ("live_doc_ops", "path"),
    ("attndoc_sidecar", "doc_key"),
    ("attndoc_sidecar_ops", "doc_key"),
];

/// What a move changed, for the store to announce and to read again.
#[derive(Debug, Default)]
pub struct OutpostRekey {
    pub sessions: bool,
    pub asks: bool,
    pub settings: bool,
    pub garden_dispatches: bool,
    pub garden_beds: bool,
    pub desktop_profiles: Vec<String>,
    pub dispatches_table: String,
    pub beds_table: String,
}

/// Moves what names the machine `from` to `to`, inside the caller's transaction.
pub fn rekey_outpost_references(
    tx: &Connection,
    from: &str,
    to: &str,
    now: &str,
) -> Result<OutpostRekey> {
    let mut moved = OutpostRekey::default();

    tx.execute(
        "UPDATE OR IGNORE outpost_outbox SET host = ? WHERE host = ?",
        [to, from],
    )
    .context(|| "outpost_outbox".to_string())?;
    tx.execute("DELETE FROM outpost_outbox WHERE host = ?", [from])
        .context(|| "outpost_outbox cleanup".to_string())?;

    let sessions = tx
        .execute("UPDATE sessions SET host = ? WHERE host = ?", [to, from])
        .context(|| "sessions host".to_string())?;
    if sessions > 0 {
        moved.sessions = true;
        tx.execute("DELETE FROM outpost_outbox WHERE host = ? AND tbl = 'sessions' AND key IN (SELECT id FROM sessions WHERE host = ? AND closed_at != '')", [to, to])
            .context(|| "closed session outbox cleanup".to_string())?;
    }
    for (what, statement) in [
        (
            "sessions launch_intent",
            "UPDATE sessions SET launch_intent = json_set(launch_intent, '$.command.outpost_id', ?) WHERE json_valid(launch_intent) AND json_extract(launch_intent, '$.command.outpost_id') = ?",
        ),
        (
            "session_launches spawn host",
            "UPDATE session_launches SET request = json_set(request, '$.spawn.host', ?) WHERE json_valid(request) AND json_extract(request, '$.spawn.host') = ?",
        ),
        (
            "session_launches command outpost_id",
            "UPDATE session_launches SET request = json_set(request, '$.policy.command.outpost_id', ?) WHERE json_valid(request) AND json_extract(request, '$.policy.command.outpost_id') = ?",
        ),
    ] {
        tx.execute(statement, [to, from])
            .context(|| what.to_string())?;
    }

    for table in ["asks", "ask_references", "ask_command_runs"] {
        let changed = tx
            .execute(
                &["UPDATE ", table, " SET host = ? WHERE host = ?"].concat(),
                [to, from],
            )
            .context(|| table.to_string())?;
        moved.asks |= changed > 0;
    }

    for table in HOST_TABLES {
        tx.execute(
            &["UPDATE OR IGNORE ", table, " SET host = ? WHERE host = ?"].concat(),
            [to, from],
        )
        .context(|| table.to_string())?;
        tx.execute(&["DELETE FROM ", table, " WHERE host = ?"].concat(), [from])
            .context(|| format!("{table} cleanup"))?;
    }

    tx.execute("UPDATE delegation_operations SET request_json = json_set(request_json, '$.resolved_host', ?) WHERE json_valid(request_json) AND json_extract(request_json, '$.resolved_host') = ?", [to, from])
        .context(|| "delegation_operations".to_string())?;
    rekey_doc_keys(tx, from, to)?;
    moved.settings = rekey_setting_keys(tx, from, to)?;
    moved.settings |= rekey_delegation_routing(tx, from, to)?;
    rekey_garden_documents(tx, from, to, &mut moved)?;
    moved.desktop_profiles = rekey_markdown_tiles(tx, from, to, now)?;
    Ok(moved)
}

fn rekey_doc_keys(tx: &Connection, from: &str, to: &str) -> Result<()> {
    let from_suffix = format!("?host={}", encode_doc_key_component(from));
    let to_suffix = format!("?host={}", encode_doc_key_component(to));
    for (table, column) in DOC_KEY_COLUMNS {
        let names_the_machine = format!(
            "substr({column}, 1, 12) = 'attn://file/'
			AND length({column}) > 12 + length(?1)
			AND substr({column}, length({column}) - length(?1) + 1) = ?1"
        );
        tx.execute(
            &format!("UPDATE OR IGNORE {table} SET {column} = substr({column}, 1, length({column}) - length(?1)) || ?2 WHERE {names_the_machine}"),
            [&from_suffix, &to_suffix],
        )
        .context(|| table.to_string())?;
        tx.execute(
            &format!("DELETE FROM {table} WHERE {names_the_machine}"),
            [&from_suffix],
        )
        .context(|| format!("{table} cleanup"))?;
    }
    Ok(())
}

fn encode_doc_key_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
            continue;
        }
        out.push('%');
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 15)]));
    }
    out
}

fn rekey_setting_keys(tx: &Connection, from: &str, to: &str) -> Result<bool> {
    let keys = scan::all_rows(tx, "SELECT key FROM settings", [], |row| scan::text(row, 0))
        .context(|| "settings".to_string())?;
    let mut moves = Vec::new();
    for key in keys {
        if let Some(next) = setting_key_on_machine(&key.0, from, to) {
            moves.push((key, Text(next)));
        }
    }
    for (key, next) in &moves {
        tx.execute(
            "INSERT OR IGNORE INTO settings (key, value) SELECT ?, value FROM settings WHERE key = ?",
            params![next, key],
        )
        .context(|| format!("settings move {}", key.lossy()))?;
        tx.execute("DELETE FROM settings WHERE key = ?", params![key])
            .context(|| format!("settings delete {}", key.lossy()))?;
    }
    Ok(!moves.is_empty())
}

fn rekey_delegation_routing(tx: &Connection, from: &str, to: &str) -> Result<bool> {
    let changed = tx
        .execute(
            "UPDATE settings SET value = ? WHERE key = 'delegation.routing' AND TRIM(value) = ?",
            [to, from],
        )
        .context(|| "delegation.routing".to_string())?;
    Ok(changed > 0)
}

fn setting_key_on_machine(key: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    SETTING_KEY_PREFIXES.iter().find_map(|prefix| {
        let rest = key.strip_prefix([prefix, from].concat().as_bytes())?;
        (rest.is_empty() || rest.starts_with(b"_"))
            .then(|| [prefix.as_bytes(), to.as_bytes(), rest].concat())
    })
}

fn rekey_garden_documents(
    tx: &Connection,
    from: &str,
    to: &str,
    moved: &mut OutpostRekey,
) -> Result<()> {
    let dispatches = read_collection(tx, "core/garden", "dispatches")
        .context(|| "garden dispatches collection".to_string())?;
    if let Some(dispatches) = dispatches.map(|found| found.table) {
        let changed = tx
            .execute(
                &["UPDATE ", &dispatches, " SET body = json_set(body, '$.machine', ?), rev = rev + 1 WHERE json_extract(body, '$.machine') = ?"].concat(),
                [to, from],
            )
            .context(|| "garden dispatches".to_string())?;
        if changed > 0 {
            moved.garden_dispatches = true;
            moved.dispatches_table = dispatches;
        }
    }

    let beds = read_collection(tx, "core/garden", "beds")
        .context(|| "garden beds collection".to_string())?;
    let Some(beds) = beds.map(|found| found.table) else {
        return Ok(());
    };
    let changed = tx
        .execute(
            &["UPDATE ", &beds, " SET body = json_set(body, '$.repo_paths', json((
			SELECT json_group_array(json_set(p.value, '$.machine', CASE WHEN json_extract(p.value, '$.machine') = ? THEN ? ELSE json_extract(p.value, '$.machine') END))
			FROM json_each(body, '$.repo_paths') p
		))), rev = rev + 1
		WHERE json_type(body, '$.repo_paths') = 'array'
		  AND EXISTS (SELECT 1 FROM json_each(body, '$.repo_paths') p WHERE json_extract(p.value, '$.machine') = ?)"].concat(),
            [from, to, from],
        )
        .context(|| "garden beds".to_string())?;
    if changed > 0 {
        moved.garden_beds = true;
        moved.beds_table = beds;
    }
    Ok(())
}

fn rekey_markdown_tiles(tx: &Connection, from: &str, to: &str, now: &str) -> Result<Vec<String>> {
    let desktops = scan::all_rows(
        tx,
        "SELECT id, profile_id, tree_json, active_pane_id, focus_history FROM desktops WHERE instr(tree_json, ?) > 0",
        [from],
        |row| {
            Ok((
                scan::text(row, 0)?,
                scan::text(row, 1)?,
                scan::text(row, 2)?,
                scan::text(row, 3)?,
                scan::text(row, 4)?,
            ))
        },
    )
    .context(|| "desktops".to_string())?;
    let mut changed_profiles = Vec::new();
    for (id, profile_id, tree, mut active, mut focus) in desktops {
        let mut doc =
            go_json::decode_first(&tree.0).context(|| format!("desktop {} tree", id.lossy()))?;
        let mut renamed = HashMap::new();
        let root = doc.root();
        if !rekey_file_tiles(&mut doc, root, from, to, &mut renamed)? {
            continue;
        }
        let mut encoded = String::new();
        doc.write(root, Numbers::AsWritten, false, &mut encoded);
        let renamed_as = |leaf: &[u8]| {
            let found = std::str::from_utf8(leaf).ok();
            found.and_then(|leaf| renamed.get(leaf))
        };
        if let Some(next) = renamed_as(&active.0) {
            active = Text::from(next.as_str());
        }
        if let Ok(mut history) = go_json::unmarshal_strings(&focus.0) {
            for leaf in history.iter_mut().flatten() {
                if let Some(next) = renamed_as(leaf.as_bytes()) {
                    leaf.clone_from(next);
                }
            }
            let written = golang::json(&history).map_err(|err| Error::new(err.to_string()))?;
            focus = Text(written.into_bytes());
        }
        tx.execute(
            "UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ?, revision = revision + 1, updated_at = ? WHERE id = ?",
            params![encoded, active, focus, now, id],
        )
        .context(|| format!("update desktop {}", id.lossy()))?;
        let profile_id = profile_id.into_string();
        if !profile_id.is_empty() && !changed_profiles.contains(&profile_id) {
            changed_profiles.push(profile_id);
        }
    }
    Ok(changed_profiles)
}

#[derive(Default, Serialize)]
struct Located {
    host: String,
    path: String,
}

/// The file a tile names, or nothing when Go's Unmarshal refuses its parameters.
fn located(params: &str) -> Option<Located> {
    let at = Target::of("");
    let members = at
        .object(go_json::valid(params.as_bytes()).ok()?, "struct")
        .ok()?;
    let mut located = Located::default();
    for (name, value) in members.unwrap_or_default() {
        let field = if equal_fold(&name, "host") {
            &mut located.host
        } else if equal_fold(&name, "path") {
            &mut located.path
        } else {
            continue;
        };
        if let Some(read) = at.string(value).ok()? {
            *field = read;
        }
    }
    Some(located)
}

fn rekey_tagged_values(params: &mut Json<'_>, id: Id, from: &str, to: &str) -> bool {
    match params.kind(id) {
        "array" => {
            let items = params.items(id).to_vec();
            let mut changed = false;
            for item in items {
                changed |=
                    attn_markdown::nested::deep(|| rekey_tagged_values(params, item, from, to));
            }
            changed
        }
        "object" => {
            let is_tagged = matches!(params.str_at(id, "attn"), Some("file" | "folder"))
                && params
                    .str_at(id, "path")
                    .is_some_and(|p| p.starts_with('/'));
            if is_tagged {
                if params.str_at(id, "machine") == Some(from) {
                    params.set_string(id, "machine", to.to_string());
                    return true;
                }
                return false;
            }
            let children: Vec<Id> = params.members(id).iter().map(|(_, child)| *child).collect();
            let mut changed = false;
            for child in children {
                changed |=
                    attn_markdown::nested::deep(|| rekey_tagged_values(params, child, from, to));
            }
            changed
        }
        _ => false,
    }
}

fn module_params_on(params: &str, from: &str, to: &str) -> Option<String> {
    let mut params = go_json::decode_first(params.as_bytes()).ok()?;
    let subject = params.get(params.root(), "subject")?;
    if !rekey_tagged_values(&mut params, subject, from, to) {
        return None;
    }
    let mut moved = String::new();
    params.write(params.root(), Numbers::AsWritten, true, &mut moved);
    Some(moved)
}

fn rekey_file_tiles(
    doc: &mut Json<'_>,
    node: Id,
    from: &str,
    to: &str,
    renamed: &mut HashMap<String, String>,
) -> Result<bool> {
    let mut changed = false;
    let children = doc.get(node, "children");
    let children = children.map(|children| doc.items(children).to_vec());
    for child in children.unwrap_or_default() {
        changed = attn_markdown::nested::deep(|| rekey_file_tiles(doc, child, from, to, renamed))?
            || changed;
    }
    if doc.str_at(node, "type") != Some("tile") {
        return Ok(changed);
    }
    let params = doc.str_at(node, "tile_params").unwrap_or_default();
    match doc.str_at(node, "tile_kind") {
        Some("markdown" | "video") => {}
        Some("module") => {
            let Some(moved) = module_params_on(params, from, to) else {
                return Ok(changed);
            };
            doc.set_string(node, "tile_params", moved);
            return Ok(true);
        }
        _ => return Ok(changed),
    }
    let Some(mut located) = located(params).filter(|located| located.host == from) else {
        return Ok(changed);
    };
    located.host = to.to_string();
    let encoded = golang::json(&located).map_err(|err| Error::new(err.to_string()))?;
    doc.set_string(node, "tile_params", encoded);
    let id = doc.str_at(node, "tile_id").unwrap_or_default().to_string();
    if id == markdown_tile_id(from, &located.path) {
        let next = markdown_tile_id(to, &located.path);
        doc.set_string(node, "tile_id", next.clone());
        renamed.insert(id, next);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_params_on_rekeys_only_tagged_file_and_folder_values() {
        let tagged_file = r#"{"module":"video","screen":"player","subject":{"attn":"file","machine":"old","path":"/srv/a.mp4"}}"#;
        let moved_file = module_params_on(tagged_file, "old", "new").expect("tagged file moved");
        assert!(moved_file.contains(r#""machine":"new""#), "{moved_file}");

        let tagged_folder = r#"{"module":"files","screen":"browser","subject":{"attn":"folder","machine":"old","path":"/srv/dir"}}"#;
        let moved_folder =
            module_params_on(tagged_folder, "old", "new").expect("tagged folder moved");
        assert!(
            moved_folder.contains(r#""machine":"new""#),
            "{moved_folder}"
        );

        let untagged =
            r#"{"module":"api","screen":"view","subject":{"machine":"old","path":"/api"}}"#;
        assert_eq!(module_params_on(untagged, "old", "new"), None);
    }
}
