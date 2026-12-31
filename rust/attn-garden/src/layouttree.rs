mod left_neighbour;
mod row;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::mem::take;

use attn_markdown::nested::{Nested, deep};
use attn_protocol::SessionID;
use attn_rt::gojson::{self, from_json, is_default, to_json, write_float};
use attn_rt::golang;
use sha2::{Digest, Sha256};

pub use left_neighbour::left_neighbour;
pub use row::{
    MovedLeaf, RowMove, RowMoveBetweenLayouts, column_of, column_traits_of, columns, from_columns,
    move_between_rows, move_in_stack, move_within_row, next_in_position, place_column, same_column,
    set_column_traits,
};

pub const DEFAULT_SPLIT_RATIO: f64 = 0.5;

pub const DIRECTION_VERTICAL: &str = "vertical";
pub const DIRECTION_HORIZONTAL: &str = "horizontal";

pub const RATIO_MODE_AUTOMATIC: &str = "automatic";
pub const RATIO_MODE_PREFERRED: &str = "preferred";

pub const TILE_KIND_MARKDOWN: &str = "markdown";
pub const TILE_KIND_BROWSER: &str = "browser";
pub const TILE_KIND_SEED: &str = "seed";
pub const TILE_KIND_NOTEBOOK: &str = "notebook";
pub const TILE_KIND_MACHINES: &str = "machines";
pub const TILE_KIND_ARTIFACT: &str = "artifact";
pub const TILE_KIND_MODULE: &str = "module";
pub const TILE_KIND_SURFACE: &str = "surface";

/// What a column was asked for. The first leaf of its stack carries it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColumnTraits {
    pub wanted_cols: i64,
    pub wanted_area_cols: i64,
    pub accordion: bool,
}

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Node {
        #[serde(rename = "type")]
        pub kind: String,
        #[serde(skip_serializing_if = "is_default")]
        pub pane_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub tile_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub tile_kind: String,
        #[serde(skip_serializing_if = "is_default")]
        pub tile_params: String,
        #[serde(skip_serializing_if = "is_default")]
        pub tile_session_id: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub show_requests: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub tabs: Vec<Tab>,
        #[serde(skip_serializing_if = "is_default")]
        pub tab_shown: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub wanted_cols: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub wanted_area_cols: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub accordion: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub window: Option<TileWindow>,
        #[serde(skip_serializing_if = "is_default")]
        pub split_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub direction: String,
        #[serde(skip_serializing_if = "is_default", serialize_with = "write_float")]
        pub ratio: f64,
        #[serde(skip_serializing_if = "is_default")]
        pub ratio_locked: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub ratio_mode: String,
        #[serde(skip_serializing_if = "is_default")]
        pub children: Nested<Vec<Node>>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Tab {
        pub id: String,
        pub url: String,
        #[serde(skip_serializing_if = "is_default")]
        pub title: String,
        #[serde(skip_serializing_if = "is_default")]
        pub name: String,
        #[serde(skip_serializing_if = "is_default")]
        pub pinned: bool,
    }

    #[derive(Clone, Copy, PartialEq, serde::Serialize)]
    pub struct TileWindow {
        #[serde(serialize_with = "write_float")]
        pub x: f64,
        #[serde(serialize_with = "write_float")]
        pub y: f64,
        #[serde(serialize_with = "write_float")]
        pub width: f64,
        #[serde(serialize_with = "write_float")]
        pub height: f64,
    }
}
to_json!(Node, Tab, TileWindow);

impl Node {
    fn is_leaf(&self) -> bool {
        self.kind == "pane" || self.kind == "tile"
    }

    fn leaf_id(&self) -> &str {
        match &self.kind[..] {
            "pane" => &self.pane_id,
            "tile" => &self.tile_id,
            _ => "",
        }
    }

    pub fn column_traits(&self) -> ColumnTraits {
        ColumnTraits {
            wanted_cols: self.wanted_cols,
            wanted_area_cols: self.wanted_area_cols,
            accordion: self.accordion,
        }
    }

    pub fn carry_column_traits(&mut self, traits: ColumnTraits) {
        self.wanted_cols = traits.wanted_cols;
        self.wanted_area_cols = traits.wanted_area_cols;
        self.accordion = traits.accordion;
    }

    fn split_in_two(&self) -> Option<(&Node, &Node)> {
        match &self.children[..] {
            [first, second, ..] if self.kind == "split" => Some((first, second)),
            _ => None,
        }
    }
}

pub fn default_layout(pane_id: &str) -> Node {
    Node {
        kind: "pane".into(),
        pane_id: pane_id.into(),
        ..Node::default()
    }
}

pub fn encode_layout(node: &Node) -> Result<String, String> {
    golang::json(node).map_err(|err| err.to_string())
}

pub fn decode_layout(layout_json: &str) -> Result<Node, String> {
    if layout_json.trim().is_empty() {
        return Ok(Node::default());
    }
    gojson::parse_nested(layout_json.as_bytes()).map_err(|err| err.to_string())
}

pub fn rebalance(mut node: Node) -> Node {
    if node.split_in_two().is_none() {
        return node;
    }
    deep(|| {
        let children = take(&mut node.children).into_iter().take(2);
        node.children = children.map(rebalance).collect();
        if node.ratio_locked {
            return node;
        }
        let [first, second] = [0, 1].map(|at| span(&node.children[at], &node.direction));
        node.ratio = first as f64 / (first + second) as f64;
        node
    })
}

/// How many tiles share the space along the direction.
fn span(node: &Node, direction: &str) -> usize {
    let mut tiles = 0;
    let mut ahead = vec![node];
    while let Some(node) = ahead.pop() {
        match node.split_in_two() {
            Some((first, second)) if node.direction == direction => ahead.extend([first, second]),
            _ => tiles += 1,
        }
    }
    tiles
}

fn ratio_or_default(ratio: f64) -> f64 {
    if ratio <= 0.0 || ratio >= 1.0 {
        return DEFAULT_SPLIT_RATIO;
    }
    ratio
}

fn direction_or_default(direction: &str) -> &'static str {
    match direction {
        DIRECTION_HORIZONTAL => DIRECTION_HORIZONTAL,
        _ => DIRECTION_VERTICAL,
    }
}

fn leaves(tree: &Node) -> Vec<&Node> {
    let mut found = Vec::new();
    let mut ahead = vec![tree];
    while let Some(node) = ahead.pop() {
        if node.is_leaf() {
            found.push(node);
        } else if node.kind == "split" {
            ahead.extend(node.children.iter().rev());
        }
    }
    found
}

fn ids(leaves: Vec<&Node>, wanted: impl Fn(&Node) -> bool) -> Vec<String> {
    let wanted = leaves.into_iter().filter(|leaf| wanted(leaf));
    wanted.map(|leaf| leaf.leaf_id().to_owned()).collect()
}

fn find_mut<'a>(node: &'a mut Node, wanted: &impl Fn(&Node) -> bool) -> Option<&'a mut Node> {
    if wanted(node) {
        return Some(node);
    }
    if node.kind != "split" {
        return None;
    }
    deep(move || {
        let children = node.children.iter_mut();
        children
            .into_iter()
            .find_map(|child| find_mut(child, wanted))
    })
}

/// A copy with the first node that is wanted changed. None when the tree holds none.
fn changed(
    tree: &Node,
    wanted: impl Fn(&Node) -> bool,
    change: impl FnOnce(&mut Node),
) -> Option<Node> {
    let mut next = tree.clone();
    change(find_mut(&mut next, &wanted)?);
    Some(next)
}

fn is_tile(tile_id: &str) -> impl Fn(&Node) -> bool {
    move |node| node.kind == "tile" && node.tile_id == tile_id
}

fn is_leaf_with_id(id: &str) -> impl Fn(&Node) -> bool {
    move |node| node.is_leaf() && node.leaf_id() == id
}

pub fn split(
    tree: &Node,
    target_leaf_id: &str,
    new_pane_id: &str,
    split_id: &str,
    direction: &str,
    ratio: f64,
) -> Option<Node> {
    changed(tree, is_leaf_with_id(target_leaf_id), |target| {
        *target = Node {
            kind: "split".into(),
            split_id: split_id.into(),
            direction: direction_or_default(direction).into(),
            ratio: ratio_or_default(ratio),
            ratio_mode: RATIO_MODE_AUTOMATIC.into(),
            children: vec![take(target), default_layout(new_pane_id)].into(),
            ..Node::default()
        };
    })
}

/// A ratio of 0 gives the split back to the automatic ones.
pub fn set_split_ratio(tree: &Node, split_id: &str, ratio: f64) -> Option<Node> {
    const MARGIN: f64 = 0.001;
    let wanted = |node: &Node| node.split_in_two().is_some() && node.split_id == split_id;
    let next = changed(tree, wanted, |split| {
        split.ratio_locked = ratio != 0.0;
        if split.ratio_locked {
            split.ratio = ratio.clamp(MARGIN, 1.0 - MARGIN);
            split.ratio_mode = RATIO_MODE_PREFERRED.into();
        } else {
            split.ratio_mode = RATIO_MODE_AUTOMATIC.into();
        }
    });
    next.map(rebalance)
}

/// The leaves that shared a column with the removed one keep what the column was asked for.
pub fn remove(tree: &Node, leaf_id: &str) -> Option<Node> {
    let traits = column_traits_of(tree, leaf_id);
    let stack = column_of(tree, leaf_id).map(|at| leaf_ids(columns(tree)[at]));
    let stayer = stack.and_then(|stack| stack.into_iter().find(|id| id != leaf_id));
    let (next, removed) = without(tree.clone(), leaf_id);
    if !removed {
        return None;
    }
    let next = next.unwrap_or_default();
    let carried = stayer.and_then(|stayer| set_column_traits(&next, &stayer, traits));
    Some(carried.unwrap_or(next))
}

/// None in place of a node that holds nothing any more, and whether a leaf went.
fn without(mut node: Node, id: &str) -> (Option<Node>, bool) {
    if node.is_leaf() {
        let gone = node.leaf_id() == id;
        return ((!gone).then_some(node), gone);
    }
    if node.kind != "split" {
        return (None, false);
    }
    deep(|| {
        let (mut children, mut removed) = (Vec::new(), false);
        for child in take(&mut node.children) {
            let (next, gone) = without(child, id);
            removed |= gone;
            children.extend(next);
        }
        if children.len() < 2 {
            return (children.pop(), removed);
        }
        children.truncate(2);
        node.children = children.into();
        (Some(node), removed)
    })
}

pub fn has_pane(tree: &Node, pane_id: &str) -> bool {
    pane_ids(tree).iter().any(|id| id == pane_id)
}

pub fn pane_ids(tree: &Node) -> Vec<String> {
    ids(leaves(tree), |leaf| leaf.kind == "pane")
}

pub fn has_tile(tree: &Node, tile_id: &str) -> bool {
    tile_ids(tree).iter().any(|id| id == tile_id)
}

pub fn tile_ids(tree: &Node) -> Vec<String> {
    ids(leaves(tree), |leaf| leaf.kind == "tile")
}

pub fn has_leaf(tree: &Node, leaf_id: &str) -> bool {
    find_leaf(tree, leaf_id).is_some()
}

pub fn leaf_ids(tree: &Node) -> Vec<String> {
    ids(leaves(tree), |_| true)
}

pub fn layout_empty(tree: &Node) -> bool {
    leaves(tree).is_empty()
}

fn find_leaf<'a>(tree: &'a Node, id: &str) -> Option<&'a Node> {
    leaves(tree).into_iter().find(|leaf| leaf.leaf_id() == id)
}

pub fn pop_out(tree: &Node, leaf_id: &str, frame: TileWindow) -> Option<Node> {
    let wanted = is_leaf_with_id(leaf_id);
    changed(tree, wanted, |leaf| leaf.window = Some(frame))
}

pub fn bring_back(tree: &Node, leaf_id: &str) -> Option<Node> {
    changed(tree, is_leaf_with_id(leaf_id), |leaf| leaf.window = None)
}

pub fn popped(tree: &Node, leaf_id: &str) -> bool {
    find_leaf(tree, leaf_id).is_some_and(|leaf| leaf.window.is_some())
}

/// The leaves that the main window shows: one with a window of its own is not among them.
pub fn main_leaf_ids(tree: &Node) -> Vec<String> {
    ids(leaves(tree), |leaf| leaf.window.is_none())
}

pub fn update_tile_session_id(tree: &Node, tile_id: &str, session_id: &str) -> Option<Node> {
    changed(tree, is_tile(tile_id), |tile| {
        tile.tile_session_id = attn_protocol::SessionID::new(session_id.trim());
    })
}

pub fn request_tile_show(tree: &Node, tile_id: &str) -> Option<Node> {
    changed(tree, is_tile(tile_id), |tile| {
        tile.show_requests = tile.show_requests.wrapping_add(1);
    })
}

pub fn update_tile_params(tree: &Node, tile_id: &str, tile_params: &str) -> Option<Node> {
    let set = |tile: &mut Node| set_tile_params(tile, tile_params);
    changed(tree, is_tile(tile_id), set)
}

pub fn replace_tile(tree: &Node, tile_id: &str, by: TileLeaf) -> Option<Node> {
    changed(tree, is_tile(tile_id), |tile| {
        tile.tile_id = by.tile_id;
        tile.tile_kind = by.tile_kind;
        tile.tile_session_id = by.tile_session_id;
        set_tile_params(tile, &by.tile_params);
    })
}

fn set_tile_params(tile: &mut Node, tile_params: &str) {
    tile.tile_params = tile_params.trim().into();
    if tile.tile_params.is_empty() {
        drop_tabs(tile);
        return;
    }
    let shown = usize::try_from(tile.tab_shown).ok();
    let Some(shown) = shown.filter(|shown| *shown < tile.tabs.len()) else {
        return;
    };
    let tab = &tile.tabs[shown];
    let shown = match tab.pinned && tab.url != tile.tile_params {
        true => show_unpinned_tab(tile),
        false => shown,
    };
    tile.tabs[shown].url = tile.tile_params.clone();
}

fn drop_tabs(tile: &mut Node) {
    tile.tabs = Vec::new();
    tile.tab_shown = 0;
}

fn show_unpinned_tab(tile: &mut Node) -> usize {
    let unpinned = tile.tabs.iter().position(|tab| !tab.pinned);
    let shown = unpinned.unwrap_or_else(|| {
        tile.tabs.push(Tab {
            id: uuid::Uuid::new_v4().to_string(),
            ..Tab::default()
        });
        tile.tabs.len() - 1
    });
    tile.tab_shown = shown as i64;
    shown
}

pub fn update_tile_tabs(tree: &Node, tile_id: &str, tabs: &[Tab], shown: i64) -> Option<Node> {
    let shown_tab = tabs.get(usize::try_from(shown).ok()?)?;
    changed(tree, is_tile(tile_id), |tile| {
        if tabs.len() > 1 || tabs[0].pinned {
            tile.tabs = tabs.to_vec();
            tile.tab_shown = shown;
        } else {
            drop_tabs(tile);
        }
        tile.tile_params = shown_tab.url.clone();
    })
}

/// The part of its split that the tile takes.
pub fn tile_fraction_by_id(tree: &Node, tile_id: &str) -> Option<f64> {
    let is_wanted = is_tile(tile_id);
    let mut ahead = vec![tree];
    while let Some(node) = ahead.pop() {
        if node.kind != "split" {
            continue;
        }
        if let [first, second] = &node.children[..] {
            if is_wanted(first) {
                return Some(node.ratio);
            }
            if is_wanted(second) {
                return Some(1.0 - node.ratio);
            }
        }
        ahead.extend(node.children.iter().rev());
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TileLeaf {
    pub tile_id: String,
    pub tile_kind: String,
    pub tile_params: String,
    pub tile_session_id: SessionID,
}

pub fn tile_leaves(tree: &Node) -> Vec<TileLeaf> {
    let tiles = leaves(tree).into_iter().filter(|leaf| leaf.kind == "tile");
    tiles
        .map(|tile| TileLeaf {
            tile_id: tile.tile_id.clone(),
            tile_kind: tile.tile_kind.clone(),
            tile_params: tile.tile_params.clone(),
            tile_session_id: tile.tile_session_id.clone(),
        })
        .collect()
}

pub fn dock_tile(tree: &Node, anchor_id: &str, at: &Placement, tile: &TileLeaf) -> Option<Node> {
    let (cleaned, tile) = tile_to_dock(tree, anchor_id, tile)?;
    insert_beside_leaf(&cleaned, anchor_id.trim(), at, tile)
}

pub fn dock_tile_beside_column(
    tree: &Node,
    anchor_id: &str,
    before: bool,
    tile: &TileLeaf,
    new_split_id: impl FnMut() -> String,
) -> Option<Node> {
    let (cleaned, tile) = tile_to_dock(tree, anchor_id, tile)?;
    place_column(&cleaned, anchor_id.trim(), before, tile, new_split_id)
}

/// The tree without the tile, and the tile with what it carried where it was.
fn tile_to_dock(tree: &Node, anchor_id: &str, tile: &TileLeaf) -> Option<(Node, Node)> {
    let (tile_id, tile_kind) = (tile.tile_id.trim(), tile.tile_kind.trim());
    let (anchor_id, session_id) = (anchor_id.trim(), tile.tile_session_id.as_str().trim());
    if tile_id.is_empty()
        || tile_kind.is_empty()
        || anchor_id.is_empty()
        || anchor_id == tile_id
        || has_pane(tree, tile_id)
    {
        return None;
    }
    let (cleaned, mut docked) = row::take_leaf_from_column(tree, tile_id).unwrap_or_else(|| {
        let new = Node {
            kind: "tile".into(),
            tile_id: tile_id.into(),
            ..Node::default()
        };
        (tree.clone(), new)
    });
    docked.tile_kind = tile_kind.into();
    if tile_kind != TILE_KIND_BROWSER {
        drop_tabs(&mut docked);
    }
    if !session_id.is_empty() {
        docked.tile_session_id = attn_protocol::SessionID::new(session_id);
    }
    set_tile_params(&mut docked, &tile.tile_params);
    Some((cleaned, docked))
}

/// Where a leaf goes beside another, in a split that is made for the two.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    direction: &'static str,
    before: bool,
    split_id: String,
    ratio: f64,
}

impl Placement {
    pub fn new(direction: &str, before: bool, split_id: &str, ratio: f64) -> Placement {
        let split_id = match split_id.trim() {
            "" => "split",
            _ => split_id,
        };
        Placement {
            direction: direction_or_default(direction),
            before,
            split_id: split_id.into(),
            ratio: ratio_or_default(ratio),
        }
    }

    fn locked_split(&self, existing: Node, incoming: Node) -> Node {
        let children = match self.before {
            true => vec![incoming, existing],
            false => vec![existing, incoming],
        };
        Node {
            kind: "split".into(),
            split_id: self.split_id.clone(),
            direction: self.direction.into(),
            ratio: self.ratio,
            ratio_locked: true,
            ratio_mode: RATIO_MODE_AUTOMATIC.into(),
            children: children.into(),
            ..Node::default()
        }
    }
}

fn insert_beside_leaf(
    tree: &Node,
    anchor_id: &str,
    at: &Placement,
    incoming: Node,
) -> Option<Node> {
    let traits = column_traits_of(tree, anchor_id);
    let next = changed(tree, is_leaf_with_id(anchor_id), |anchor| {
        *anchor = at.locked_split(take(anchor), incoming);
    })?;
    if at.direction != DIRECTION_HORIZONTAL {
        return Some(next);
    }
    set_column_traits(&next, anchor_id, traits)
}

/// Beside the whole layout when no anchor is named.
pub fn place_leaf(tree: &Node, anchor_id: &str, at: &Placement, incoming: Node) -> Option<Node> {
    if anchor_id.is_empty() {
        return Some(at.locked_split(tree.clone(), incoming));
    }
    insert_beside_leaf(tree, anchor_id, at, incoming)
}

#[derive(Debug, Clone, PartialEq)]
pub struct MoveBetweenLayoutsResult {
    pub source_layout: Node,
    pub target_layout: Node,
    pub leaf: Node,
    pub final_leaf_id: String,
}

pub fn move_leaf_between_layouts(
    source: &Node,
    target: &Node,
    leaf_id: &str,
    anchor_id: &str,
    at: &Placement,
    conflict_suffix: &str,
) -> Option<MoveBetweenLayoutsResult> {
    let leaf_id = Some(leaf_id.trim()).filter(|id| !id.is_empty())?;
    let moved = find_leaf(source, leaf_id)?.clone();
    let moved = renamed_to_avoid(target, moved, conflict_suffix);
    if has_leaf(target, moved.leaf_id()) {
        return None;
    }
    let target_layout = match layout_empty(target) {
        true => moved.clone(),
        false => place_leaf(target, anchor_id.trim(), at, moved.clone())?,
    };
    Some(MoveBetweenLayoutsResult {
        source_layout: remove(source, leaf_id)?,
        target_layout,
        final_leaf_id: moved.leaf_id().into(),
        leaf: moved,
    })
}

fn renamed_to_avoid(target: &Node, mut leaf: Node, conflict_suffix: &str) -> Node {
    if !has_leaf(target, leaf.leaf_id()) {
        return leaf;
    }
    let suffix = match conflict_suffix.trim() {
        "" => "moved",
        suffix => suffix,
    };
    let renamed = format!("{}-{suffix}", leaf.leaf_id());
    match &leaf.kind[..] {
        "pane" => leaf.pane_id = renamed,
        _ => leaf.tile_id = renamed,
    }
    leaf
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub path: String,
    pub reason: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ValidationError { path, reason } = self;
        write!(to, "layout tree invalid at {path}: {reason}")
    }
}

impl std::error::Error for ValidationError {}

fn invalid(path: &str, reason: String) -> Result<(), ValidationError> {
    let path = path.into();
    Err(ValidationError { path, reason })
}

pub fn validate(tree: &Node) -> Result<(), ValidationError> {
    if tree.kind.is_empty() && tree.tabs.is_empty() && tree.tab_shown == 0 {
        return Ok(());
    }
    validate_node(tree, "root", &mut HashMap::new())
}

fn validate_node(
    node: &Node,
    path: &str,
    seen: &mut HashMap<String, String>,
) -> Result<(), ValidationError> {
    match &node.kind[..] {
        "pane" => {
            validate_no_tabs(node, path, || format!("pane {}", node.pane_id))?;
            claim_node_id(seen, path, &node.pane_id, "pane")
        }
        "tile" => {
            if node.tile_kind.trim().is_empty() {
                return invalid(path, format!("tile {} has no kind", node.tile_id));
            }
            claim_node_id(seen, path, &node.tile_id, "tile")?;
            if node.tile_kind == TILE_KIND_BROWSER {
                return validate_browser_tabs(node, path);
            }
            validate_no_tabs(node, path, || format!("tile {}", node.tile_id))
        }
        "split" => deep(|| validate_split(node, path, seen)),
        kind => invalid(path, format!("unknown node type {kind}")),
    }
}

fn claim_node_id(
    seen: &mut HashMap<String, String>,
    path: &str,
    id: &str,
    what: &str,
) -> Result<(), ValidationError> {
    if id.is_empty() || id.trim() != id {
        return invalid(path, format!("{what} id is empty or padded"));
    }
    if let Some(previous) = seen.get(id) {
        return invalid(
            path,
            format!("{what} id {id} is already used at {previous}"),
        );
    }
    seen.insert(id.into(), path.into());
    Ok(())
}

fn validate_split(
    node: &Node,
    path: &str,
    seen: &mut HashMap<String, String>,
) -> Result<(), ValidationError> {
    let Node {
        split_id,
        direction,
        ratio,
        ..
    } = node;
    let refused = |reason: &str| invalid(path, format!("split {split_id} {reason}"));
    validate_no_tabs(node, path, || format!("split {split_id}"))?;
    if node.window.is_some() {
        return refused("has a window; only a pane or tile can pop out");
    }
    claim_node_id(seen, path, split_id, "split")?;
    if direction != DIRECTION_VERTICAL && direction != DIRECTION_HORIZONTAL {
        return refused(&format!("has direction {direction}"));
    }
    if !(*ratio > 0.0 && *ratio < 1.0) {
        return refused("has a ratio outside (0,1)");
    }
    if node.children.len() != 2 {
        return refused("does not have exactly two children");
    }
    for (at, child) in node.children.iter().enumerate() {
        validate_node(child, &format!("{path}/{split_id}[{at}]"), seen)?;
    }
    Ok(())
}

fn validate_no_tabs(
    node: &Node,
    path: &str,
    what: impl Fn() -> String,
) -> Result<(), ValidationError> {
    if !node.tabs.is_empty() || node.tab_shown != 0 {
        let what = what();
        return invalid(
            path,
            format!("{what} has tabs; only a browser tile has tabs"),
        );
    }
    Ok(())
}

fn validate_browser_tabs(node: &Node, path: &str) -> Result<(), ValidationError> {
    let refused = |reason: &str| invalid(path, format!("browser tile {} {reason}", node.tile_id));
    match &node.tabs[..] {
        [] if node.tab_shown != 0 => return refused("has tab_shown without tabs"),
        [] => return Ok(()),
        [only] if !only.pinned => {
            return refused("has one unpinned tab; such a browser tile omits tabs");
        }
        _ => {}
    }
    let shown = usize::try_from(node.tab_shown).ok();
    let Some(shown) = shown.and_then(|shown| node.tabs.get(shown)) else {
        return refused("has tab_shown outside tabs");
    };
    let mut seen = HashSet::new();
    for tab in &node.tabs {
        if tab.id.is_empty() || tab.id.trim() != tab.id {
            return refused("has an empty or padded tab id");
        }
        if !seen.insert(&tab.id) {
            return refused(&format!("uses duplicate tab id {}", tab.id));
        }
        if tab.url.trim().is_empty() {
            return refused("has a tab without a url");
        }
    }
    if shown.url != node.tile_params {
        return refused("shown tab url does not match tile_params");
    }
    Ok(())
}

pub fn markdown_tile_id(machine: &str, path: &str) -> String {
    let sum = Sha256::digest(format!("{machine}\0{path}"));
    let hex: String = sum[..8].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("tile-markdown-{hex}")
}
