//! Go's internal/store/migration_1797979572636696_view_tiles_leave_desktops.go.

use std::collections::{HashMap, HashSet};

use attn_garden::layouttree::{
    Node, TileLeaf, encode_layout, has_tile, layout_empty, leaf_ids, next_in_position, remove,
    replace_tile, tile_leaves,
};
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::{Error, Result};
use crate::go_json::{self, Value};
use crate::layouttree::decode_layout;
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let desktops = scan::all_rows(
        tx,
        r#"SELECT id, tree_json, active_pane_id, focus_history FROM desktops WHERE instr(tree_json, '\"view\"') > 0"#,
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
    for (id, tree, stored_active, focus) in desktops {
        let before = decode_layout(&tree.0)
            .map_err(|err| Error::new(format!("desktop {id} tree: {err}")))?;
        let history = go_json::unmarshal_strings(&focus.0)
            .map_err(|err| Error::new(format!("desktop {id} focus history: {err}")))?
            .unwrap_or_default();
        let (after, renamed) = without_view_tiles(before.clone());
        if renamed.is_empty() {
            continue;
        }
        let live: HashSet<String> = leaf_ids(&after).into_iter().collect();
        let mut kept: Vec<String> = Vec::new();
        for leaf in history {
            let leaf = renamed.get(&leaf).cloned().unwrap_or(leaf);
            if live.contains(&leaf) && !kept.contains(&leaf) {
                kept.push(leaf);
            }
        }
        let was = std::str::from_utf8(&stored_active.0).ok();
        let mut active = stored_active.clone();
        if let Some((was, to)) = was.and_then(|was| Some((was, renamed.get(was)?))) {
            let next = match live.contains(to) {
                true => to.clone(),
                false => next_in_position(&before, was, &live, &kept).unwrap_or_default(),
            };
            active = Text::from(next);
        }
        let mut tree = String::new();
        if !layout_empty(&after) {
            tree = encode_layout(&after).map_err(Error::new)?;
        }
        tx.execute(
            r#"UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ? WHERE id = ?"#,
            params![tree, active, golang::json(&kept).map_err(|err| Error::new(err.to_string()))?, id],
        )?;
    }
    Ok(())
}

fn module_screen_in_place_of(view: &str) -> Option<TileLeaf> {
    let (tile_id, tile_params) = match view {
        "attn" => (
            "tile-module-about-attn",
            r#"{"module":"about","screen":"attn"}"#,
        ),
        "sessions" => (
            "tile-module-sessions-home",
            r#"{"module":"sessions","screen":"home"}"#,
        ),
        "pull-requests" => (
            "tile-module-pull-requests-pull-requests",
            r#"{"module":"pull-requests","screen":"pull-requests"}"#,
        ),
        _ => return None,
    };
    Some(TileLeaf {
        tile_id: tile_id.into(),
        tile_kind: "module".into(),
        tile_params: tile_params.into(),
        tile_session_id: attn_protocol::SessionID::default(),
    })
}

fn without_view_tiles(mut tree: Node) -> (Node, HashMap<String, String>) {
    let mut renamed = HashMap::new();
    for tile in tile_leaves(&tree) {
        if tile.tile_kind != "markdown" {
            continue;
        }
        let Some(view) = shown_view(&tile.tile_params) else {
            continue;
        };
        let screen = module_screen_in_place_of(&view);
        let new_id = screen.as_ref().map(|screen| screen.tile_id.clone());
        renamed.insert(tile.tile_id.clone(), new_id.unwrap_or_default());
        let next = match screen {
            Some(screen) if !has_tile(&tree, &screen.tile_id) => {
                replace_tile(&tree, &tile.tile_id, screen)
            }
            _ => remove(&tree, &tile.tile_id),
        };
        if let Some(next) = next {
            tree = next;
        }
    }
    (tree, renamed)
}

fn shown_view(tile_params: &str) -> Option<String> {
    let json = go_json::unmarshal(tile_params.as_bytes()).ok()?;
    let root = json.root();
    if !matches!(json.value(root), Value::Null | Value::Object(_)) {
        return None;
    }
    let mut view = String::new();
    for (name, member) in json.members(root) {
        if go_json::field(name, &["view"]).is_none() {
            continue;
        }
        match json.value(*member) {
            Value::Null => {}
            Value::String(named) => view.clone_from(named),
            _ => return None,
        }
    }
    Some(view).filter(|view| !view.is_empty())
}
