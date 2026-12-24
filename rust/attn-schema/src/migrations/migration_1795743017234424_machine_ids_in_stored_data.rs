//! Go's internal/store/migration_1795743017234424_machine_ids_in_stored_data.go.

use std::collections::HashMap;
use std::fmt::Write as _;

use attn_markdown::nested::deep;
use attn_rt::golang;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

use crate::documents::read_collection;
use crate::error::{Context, Error, Result};
use crate::go_json::{self, Id, Json, Numbers};
use crate::scan::{self, Text};

const TRIGGERS_AND_TABLE: &[&str] = &[
    r#"CREATE TABLE machines ( id TEXT PRIMARY KEY, name TEXT NOT NULL, transport TEXT NOT NULL CHECK (transport IN ('self','ssh','reverse')), destination TEXT NOT NULL DEFAULT '', host_key TEXT, daemon_id TEXT UNIQUE, added_at TEXT NOT NULL, paired_at TEXT, home TEXT )"#,
    r#"CREATE UNIQUE INDEX machines_one_self ON machines(transport) WHERE transport = 'self'"#,
    r#"CREATE UNIQUE INDEX machines_destination ON machines(destination) WHERE transport != 'self'"#,
    r#"INSERT INTO machines (id, name, transport, destination, host_key, daemon_id, added_at, paired_at, home) SELECT id, name, 'ssh', destination, host_key, daemon_id, added_at, paired_at, home FROM outposts"#,
    r#"DROP TRIGGER outpost_copy_binding_delete"#,
    r#"DROP TRIGGER outpost_copy_binding_insert"#,
    r#"DROP TRIGGER outpost_copy_binding_update"#,
    r#"DROP TRIGGER outpost_copy_session_delete"#,
    r#"DROP TRIGGER outpost_copy_session_insert"#,
    r#"DROP TRIGGER outpost_copy_session_update"#,
    r#"DROP TRIGGER outpost_copy_setting_delete"#,
    r#"DROP TRIGGER outpost_copy_setting_insert"#,
    r#"DROP TRIGGER outpost_copy_setting_update"#,
    r#"DROP TABLE outposts"#,
    r#"CREATE TRIGGER outpost_copy_binding_delete AFTER DELETE ON terminal_bindings WHEN EXISTS (SELECT 1 FROM sessions s JOIN machines m ON m.id = s.host WHERE s.id = OLD.session_id AND m.transport != 'self') BEGIN DELETE FROM outpost_outbox WHERE tbl = 'terminal_bindings' AND key = OLD.terminal_id; INSERT INTO outpost_outbox (host, tbl, key) SELECT host, 'terminal_bindings', OLD.terminal_id FROM sessions WHERE id = OLD.session_id; END"#,
    r#"CREATE TRIGGER outpost_copy_binding_insert AFTER INSERT ON terminal_bindings WHEN EXISTS (SELECT 1 FROM sessions s JOIN machines m ON m.id = s.host WHERE s.id = NEW.session_id AND m.transport != 'self') BEGIN DELETE FROM outpost_outbox WHERE tbl = 'terminal_bindings' AND key = NEW.terminal_id; INSERT INTO outpost_outbox (host, tbl, key) SELECT host, 'terminal_bindings', NEW.terminal_id FROM sessions WHERE id = NEW.session_id; END"#,
    r#"CREATE TRIGGER outpost_copy_binding_update AFTER UPDATE ON terminal_bindings WHEN EXISTS (SELECT 1 FROM sessions s JOIN machines m ON m.id = s.host WHERE s.id IN (OLD.session_id, NEW.session_id) AND m.transport != 'self') BEGIN DELETE FROM outpost_outbox WHERE tbl = 'terminal_bindings' AND key = NEW.terminal_id; INSERT INTO outpost_outbox (host, tbl, key) SELECT s.host, 'terminal_bindings', NEW.terminal_id FROM sessions s JOIN machines m ON m.id = s.host WHERE s.id IN (OLD.session_id, NEW.session_id) AND m.transport != 'self' LIMIT 1; END"#,
    r#"CREATE TRIGGER outpost_copy_session_delete AFTER DELETE ON sessions WHEN EXISTS (SELECT 1 FROM machines WHERE id = OLD.host AND transport != 'self') BEGIN DELETE FROM outpost_outbox WHERE tbl = 'sessions' AND key = OLD.id; INSERT INTO outpost_outbox (host, tbl, key) VALUES (OLD.host, 'sessions', OLD.id); END"#,
    r#"CREATE TRIGGER outpost_copy_session_insert AFTER INSERT ON sessions WHEN EXISTS (SELECT 1 FROM machines WHERE id = NEW.host AND transport != 'self') BEGIN DELETE FROM outpost_outbox WHERE tbl = 'sessions' AND key = NEW.id; INSERT INTO outpost_outbox (host, tbl, key) VALUES (NEW.host, 'sessions', NEW.id); END"#,
    r#"CREATE TRIGGER outpost_copy_session_update AFTER UPDATE ON sessions WHEN EXISTS (SELECT 1 FROM machines WHERE id = NEW.host AND transport != 'self') BEGIN DELETE FROM outpost_outbox WHERE tbl = 'sessions' AND key = NEW.id; INSERT INTO outpost_outbox (host, tbl, key) VALUES (NEW.host, 'sessions', NEW.id); END"#,
    r#"CREATE TRIGGER outpost_copy_setting_delete AFTER DELETE ON settings WHEN OLD.copied_from = '' AND attn_home_setting(OLD.key) BEGIN DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = OLD.key; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'settings', OLD.key FROM machines WHERE transport != 'self'; END"#,
    r#"CREATE TRIGGER outpost_copy_setting_insert AFTER INSERT ON settings WHEN NEW.copied_from = '' AND attn_home_setting(NEW.key) BEGIN DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = NEW.key; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'settings', NEW.key FROM machines WHERE transport != 'self'; END"#,
    r#"CREATE TRIGGER outpost_copy_setting_update AFTER UPDATE ON settings WHEN NEW.copied_from = '' AND attn_home_setting(NEW.key) BEGIN DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = NEW.key; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'settings', NEW.key FROM machines WHERE transport != 'self'; END"#,
];

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let own = uuid::Uuid::new_v4().to_string();
    for statement in TRIGGERS_AND_TABLE {
        tx.execute_batch(statement)
            .context(|| statement.to_string())?;
    }
    tx.execute(
        r#"INSERT INTO machines (id, name, transport, added_at) VALUES (?, '', 'self', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))"#,
        [&own],
    )?;
    for table in [
        "sessions",
        "recent_locations",
        "file_activity",
        "markdown_annotation_drafts",
        "code_nav_setups",
    ] {
        tx.execute(
            &[r#"UPDATE "#, table, r#" SET host = ? WHERE host = ''"#].concat(),
            [&own],
        )
        .context(|| table.to_string())?;
        for op in ["INSERT", "UPDATE"] {
            tx.execute_batch(
                &[
                    r#"CREATE TRIGGER machine_required_"#,
                    table,
                    r#"_"#,
                    &op.to_lowercase(),
                    r#" BEFORE "#,
                    op,
                    r#" ON "#,
                    table,
                    r#" WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, '"#,
                    table,
                    r#".host must name a machine'); END"#,
                ]
                .concat(),
            )?;
        }
    }
    tx.execute(
        r#"UPDATE delegation_operations SET request_json = json_set(request_json, '$.resolved_host', ?) WHERE json_valid(request_json) AND json_extract(request_json, '$.resolved_host') = ''"#,
        [&own],
    )?;
    migrate_machine_setting_keys(tx, &own)?;
    migrate_garden_machines(tx, &own)?;
    migrate_markdown_tiles(tx, &own)
}

const SETTING_PREFIXES: [&str; 2] = [
    "code_review_setup_offer_local_",
    "new_session_destination_local_",
];

fn migrate_machine_setting_keys(tx: &Connection, own: &str) -> Result<()> {
    let of_the_machine = r#"(key = 'new_session_yolo_local' OR substr(key, 1, 30) = 'code_review_setup_offer_local_' OR substr(key, 1, 30) = 'new_session_destination_local_')"#;
    tx.execute_batch(
        &[
            r#"DELETE FROM settings WHERE copied_from != '' AND "#,
            of_the_machine,
        ]
        .concat(),
    )?;
    let entries = scan::all_rows(
        tx,
        &[
            r#"SELECT key, value FROM settings WHERE copied_from = '' AND "#,
            of_the_machine,
        ]
        .concat(),
        [],
        |row| Ok((scan::text(row, 0)?, scan::optional_text(row, 1)?)),
    )?;
    for (key, value) in entries {
        let mut next = format!("new_session_yolo_{own}").into_bytes();
        for prefix in SETTING_PREFIXES {
            if let Some(rest) = key.0.strip_prefix(prefix.as_bytes()) {
                let stem = prefix.strip_suffix("local_").unwrap_or(prefix);
                next = [stem.as_bytes(), own.as_bytes(), b"_", rest].concat();
            }
        }
        tx.execute(
            r#"DELETE FROM settings WHERE key = ? AND copied_from = ''"#,
            params![key],
        )?;
        tx.execute(
            r#"INSERT INTO settings (key, value, copied_from) VALUES (?, ?, '')"#,
            params![Text(next), value],
        )?;
    }
    Ok(())
}

fn migrate_garden_machines(tx: &Connection, own: &str) -> Result<()> {
    if let Some(dispatches) =
        read_collection(tx, "core/garden", "dispatches")?.map(|found| found.table)
    {
        tx.execute(&[r#"UPDATE "#, &dispatches, r#" SET body = json_set(body, '$.machine', ?), rev = rev + 1 WHERE json_extract(body, '$.machine') = ''"#].concat(), [own])?;
    }
    let Some(beds) = read_collection(tx, "core/garden", "beds")?.map(|found| found.table) else {
        return Ok(());
    };
    tx.execute(&[r#"UPDATE "#, &beds, r#" SET body = json_set(body, '$.repo_paths', json((
			SELECT json_group_array(json_set(p.value, '$.machine', CASE WHEN json_extract(p.value, '$.machine') = '' THEN ? ELSE json_extract(p.value, '$.machine') END))
			FROM json_each(body, '$.repo_paths') p
		))), rev = rev + 1
		WHERE EXISTS (SELECT 1 FROM json_each(body, '$.repo_paths') p WHERE json_extract(p.value, '$.machine') = '')"#].concat(), [own])?;
    Ok(())
}

fn markdown_tile_id(key: &str) -> String {
    let mut id = String::from("tile-markdown-");
    for byte in &Sha256::digest(key.as_bytes())[..8] {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn migrate_markdown_tiles(tx: &Connection, own: &str) -> Result<()> {
    let desktops = scan::all_rows(
        tx,
        r#"SELECT id, tree_json, active_pane_id, focus_history FROM desktops WHERE tree_json LIKE '%"markdown"%'"#,
        [],
        |row| {
            Ok((
                scan::text(row, 0)?,
                scan::text(row, 1)?,
                scan::text(row, 2)?,
                scan::text(row, 3)?,
            ))
        },
    )?;
    for (id, tree, mut active, mut focus) in desktops {
        let mut doc = go_json::decode_first(&tree.0)
            .map_err(|err| Error::new(format!("desktop {id} tree: {err}")))?;
        let mut renamed = HashMap::new();
        let root = doc.root();
        if !place_markdown_tiles(&mut doc, root, own, &mut renamed) {
            continue;
        }
        let mut encoded = String::new();
        doc.write(root, Numbers::AsWritten, false, &mut encoded);
        let renamed_as = |leaf: &[u8]| {
            let found = std::str::from_utf8(leaf).ok();
            found.and_then(|leaf| renamed.get(leaf))
        };
        if let Some(next) = renamed_as(&active.0) {
            active = Text(next.clone().into_bytes());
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
            r#"UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ? WHERE id = ?"#,
            params![encoded, active, focus, id],
        )?;
    }
    Ok(())
}

fn place_markdown_tiles(
    doc: &mut Json<'_>,
    node: Id,
    own: &str,
    renamed: &mut HashMap<String, String>,
) -> bool {
    let mut changed = false;
    let children = doc.get(node, "children");
    let children = children.map(|children| doc.items(children).to_vec());
    for child in children.unwrap_or_default() {
        changed = deep(|| place_markdown_tiles(doc, child, own, renamed)) || changed;
    }
    let params = doc.str_at(node, "tile_params").unwrap_or_default().trim();
    if doc.str_at(node, "type") != Some("tile")
        || doc.str_at(node, "tile_kind") != Some("markdown")
        || params.is_empty()
        || params.starts_with('{')
    {
        return changed;
    }
    let params = params.to_string();
    let mut located = String::from(r#"{"host":"#);
    located.push_str(&go_json::write_string(own));
    located.push_str(r#","path":"#);
    located.push_str(&go_json::write_string(&params));
    located.push('}');
    doc.set_string(node, "tile_params", located);
    let id = doc.str_at(node, "tile_id").unwrap_or_default().to_string();
    if id == markdown_tile_id(&params) {
        let next = markdown_tile_id(&format!("{own}\x00{params}"));
        doc.set_string(node, "tile_id", next.clone());
        renamed.insert(id, next);
    }
    true
}
