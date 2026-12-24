use attn_rt::gojson::{self, from_json, to_json};
use attn_rt::golang;

use crate::layouttree::{
    self, DIRECTION_HORIZONTAL, DIRECTION_VERTICAL, Node, RATIO_MODE_AUTOMATIC, TILE_KIND_MODULE,
    TileLeaf,
};

pub const DESKTOP_KIND_DESKTOP: &str = "desktop";
pub const DESKTOP_KIND_HOME: &str = "home";

pub const HOME_DESKTOP_LABEL: &str = "Home";

pub fn home_desktop_id(profile_id: &str) -> String {
    format!("{profile_id}/home")
}

/// The part of Home's first column that about's attn screen takes above Sessions. The screenshot tour's home-desktop scene
/// (852 pt column) gives it 273 pt at 0.32; the screen takes 268 pt with its logo and the what's-new line (measured
/// 2026-11-28 on a test instance).
const HOME_ATTN_SHARE: f64 = 0.32;

from_json! {
    #[derive(PartialEq, serde::Serialize)]
    struct ModuleScreen {
        module: String,
        screen: String,
    }
}
to_json!(ModuleScreen);

const HOME_ATTN: (&str, &str) = ("about", "attn");
const HOME_SESSIONS: (&str, &str) = ("sessions", "home");
const HOME_PULL_REQUESTS: (&str, &str) = ("pull-requests", "pull-requests");

fn tile((module, screen): (&str, &str)) -> Node {
    let shown = ModuleScreen {
        module: module.into(),
        screen: screen.into(),
    };
    Node {
        kind: "tile".into(),
        tile_id: format!("tile-module-{module}-{screen}"),
        tile_kind: TILE_KIND_MODULE.into(),
        tile_params: golang::json(&shown).unwrap_or_default(),
        ..Node::default()
    }
}

pub fn home_built_in_tile(tile: &TileLeaf) -> bool {
    if tile.tile_kind != TILE_KIND_MODULE {
        return false;
    }
    let shown = gojson::read::<ModuleScreen>(tile.tile_params.as_bytes());
    shown.is_some_and(|shown| {
        let shown = (&shown.module[..], &shown.screen[..]);
        [HOME_ATTN, HOME_SESSIONS, HOME_PULL_REQUESTS].contains(&shown)
    })
}

/// Home's own tiles as they are at first, with what else stood there to their right.
pub fn reset_home_tree(tree: &Node, new_split_id: impl FnMut() -> String) -> Node {
    let mut rest = tree.clone();
    for tile in layouttree::tile_leaves(tree) {
        if home_built_in_tile(&tile) {
            rest = layouttree::remove(&rest, &tile.tile_id).unwrap_or(rest);
        }
    }
    let home = home_tree();
    let columns = layouttree::columns(&home).into_iter();
    let columns = columns.chain(layouttree::columns(&rest)).cloned();
    layouttree::from_columns(columns.collect(), new_split_id)
}

pub fn home_tree() -> Node {
    let first_column = Node {
        kind: "split".into(),
        split_id: "home-first-column".into(),
        direction: DIRECTION_HORIZONTAL.into(),
        ratio: HOME_ATTN_SHARE,
        ratio_locked: true,
        children: vec![tile(HOME_ATTN), tile(HOME_SESSIONS)].into(),
        ..Node::default()
    };
    Node {
        kind: "split".into(),
        split_id: "home-row".into(),
        direction: DIRECTION_VERTICAL.into(),
        ratio: 0.5,
        ratio_mode: RATIO_MODE_AUTOMATIC.into(),
        children: vec![first_column, tile(HOME_PULL_REQUESTS)].into(),
        ..Node::default()
    }
}
