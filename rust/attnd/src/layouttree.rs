use serde::{Deserialize, Serialize};

pub const DIRECTION_VERTICAL: &str = "vertical";
pub const DIRECTION_HORIZONTAL: &str = "horizontal";
const RATIO_MODE_AUTOMATIC: &str = "automatic";
const DEFAULT_SPLIT_RATIO: f64 = 0.5;

fn zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// What a column was asked for. The first leaf of its stack carries it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnTraits {
    #[serde(skip_serializing_if = "zero")]
    wanted_cols: i64,
    #[serde(skip_serializing_if = "zero")]
    wanted_area_cols: i64,
    #[serde(skip_serializing_if = "zero")]
    accordion: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tab {
    id: String,
    url: String,
    #[serde(skip_serializing_if = "zero")]
    title: String,
    #[serde(skip_serializing_if = "zero")]
    pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// A pane, a tile or a split. Nothing here opens or changes a tile, and a desktop that holds some keeps them as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Node {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "zero")]
    pub pane_id: String,
    #[serde(skip_serializing_if = "zero")]
    tile_id: String,
    #[serde(skip_serializing_if = "zero")]
    tile_kind: String,
    #[serde(skip_serializing_if = "zero")]
    tile_params: String,
    #[serde(skip_serializing_if = "zero")]
    tile_session_id: String,
    #[serde(skip_serializing_if = "zero")]
    show_requests: i64,
    #[serde(skip_serializing_if = "zero")]
    tabs: Vec<Tab>,
    #[serde(skip_serializing_if = "zero")]
    tab_shown: i64,
    #[serde(flatten)]
    traits: ColumnTraits,
    #[serde(skip_serializing_if = "zero")]
    window: Option<Window>,
    #[serde(skip_serializing_if = "zero")]
    pub split_id: String,
    #[serde(skip_serializing_if = "zero")]
    pub direction: String,
    #[serde(skip_serializing_if = "zero")]
    pub ratio: f64,
    #[serde(skip_serializing_if = "zero")]
    pub ratio_locked: bool,
    #[serde(skip_serializing_if = "zero")]
    pub ratio_mode: String,
    #[serde(skip_serializing_if = "zero")]
    pub children: Vec<Node>,
}

impl Node {
    fn leaf_id(&self) -> Option<&str> {
        match &self.kind[..] {
            "pane" => Some(&self.pane_id),
            "tile" => Some(&self.tile_id),
            _ => None,
        }
    }

    fn leaves(&self) -> Vec<&Node> {
        if self.leaf_id().is_some() {
            return vec![self];
        }
        self.children.iter().flat_map(Node::leaves).collect()
    }
}

pub fn default_layout(pane_id: &str) -> Node {
    Node {
        kind: "pane".into(),
        pane_id: pane_id.into(),
        ..Default::default()
    }
}

pub fn layout_empty(node: &Node) -> bool {
    node.leaves().is_empty()
}

fn ids(leaves: Vec<&Node>) -> Vec<String> {
    let ids = leaves.into_iter().filter_map(Node::leaf_id);
    ids.map(String::from).collect()
}

pub fn leaf_ids(node: &Node) -> Vec<String> {
    ids(node.leaves())
}

/// The leaves the main window shows: a leaf with a window of its own is not one.
pub fn main_leaf_ids(node: &Node) -> Vec<String> {
    let mut leaves = node.leaves();
    leaves.retain(|leaf| leaf.window.is_none());
    ids(leaves)
}

fn columns(tree: &Node) -> Vec<Node> {
    if tree.kind.is_empty() {
        return Vec::new();
    }
    if tree.kind == "split" && tree.direction == DIRECTION_VERTICAL && tree.children.len() == 2 {
        return tree.children.iter().flat_map(columns).collect();
    }
    vec![tree.clone()]
}

fn split(direction: &str, ratio: f64, children: Vec<Node>) -> Node {
    Node {
        kind: "split".into(),
        split_id: format!("split-{}", uuid::Uuid::new_v4()),
        direction: direction.into(),
        ratio,
        ratio_mode: RATIO_MODE_AUTOMATIC.into(),
        children,
        ..Default::default()
    }
}

fn from_columns(mut columns: Vec<Node>) -> Node {
    let Some(mut tree) = columns.pop() else {
        return Node::default();
    };
    let mut wide = 1.0;
    while let Some(column) = columns.pop() {
        wide += 1.0;
        tree = split(DIRECTION_VERTICAL, 1.0 / wide, vec![column, tree]);
    }
    tree
}

/// The pane takes a column of its own, right of the one that holds the anchor, or last without an anchor. None when no
/// column holds it.
pub fn place_column(tree: &Node, anchor: Option<&str>, pane_id: &str) -> Option<Node> {
    let mut row = columns(tree);
    let at = match anchor {
        Some(anchor) => {
            let holds = |column| leaf_ids(column).iter().any(|leaf| leaf == anchor);
            row.iter().position(holds)? + 1
        }
        None => row.len(),
    };
    row.insert(at, default_layout(pane_id));
    Some(from_columns(row))
}

/// The pane takes the lower half of the leaf it goes below. None when the tree does not hold that leaf.
pub fn split_below(tree: &Node, leaf: &str, pane_id: &str) -> Option<Node> {
    if tree.leaf_id() == Some(leaf) {
        let children = vec![tree.clone(), default_layout(pane_id)];
        return Some(split(DIRECTION_HORIZONTAL, DEFAULT_SPLIT_RATIO, children));
    }
    let at = |(at, child)| Some((at, split_below(child, leaf, pane_id)?));
    let (at, changed) = tree.children.iter().enumerate().find_map(at)?;
    let mut tree = tree.clone();
    tree.children[at] = changed;
    Some(tree)
}

/// For a desktop that has never held a pane: the pane goes beside all its tiles.
pub fn dock_beside(tree: Node, direction: &str, pane_id: &str) -> Node {
    let children = vec![tree, default_layout(pane_id)];
    let mut docked = split(direction, DEFAULT_SPLIT_RATIO, children);
    docked.ratio_locked = true;
    docked
}

fn without_leaf(node: &Node, id: &str) -> Node {
    if let Some(leaf) = node.leaf_id() {
        return if leaf == id {
            Node::default()
        } else {
            node.clone()
        };
    }
    let mut children: Vec<Node> = node
        .children
        .iter()
        .map(|child| without_leaf(child, id))
        .filter(|child| !layout_empty(child))
        .collect();
    match children.len() {
        0 => Node::default(),
        1 => children.remove(0),
        _ => Node {
            children,
            ..node.clone()
        },
    }
}

fn give_traits(node: &mut Node, stack: &[String], traits: ColumnTraits) {
    if let Some(at) = node
        .leaf_id()
        .and_then(|id| stack.iter().position(|leaf| leaf == id))
    {
        node.traits = if at == 0 { traits } else { Default::default() };
    }
    for child in &mut node.children {
        give_traits(child, stack, traits);
    }
}

/// The leaves that shared a column with the removed one keep what the column was asked for.
pub fn remove(tree: &Node, id: &str) -> Node {
    let mut next = without_leaf(tree, id);
    let holds = |column: &Node, id: &str| leaf_ids(column).iter().any(|leaf| leaf == id);
    let Some(column) = columns(tree).into_iter().find(|column| holds(column, id)) else {
        return next;
    };
    let traits = column.leaves()[0].traits;
    let stayer = leaf_ids(&column).into_iter().find(|leaf| leaf != id);
    let stack = stayer.and_then(|stayer| {
        let after = columns(&next).into_iter();
        after.into_iter().find(|column| holds(column, &stayer))
    });
    if let Some(stack) = stack {
        give_traits(&mut next, &leaf_ids(&stack), traits);
    }
    next
}

fn span(node: &Node, direction: &str) -> f64 {
    if node.kind == "split" && node.direction == direction && node.children.len() == 2 {
        return node
            .children
            .iter()
            .map(|child| span(child, direction))
            .sum();
    }
    1.0
}

pub fn rebalance(mut node: Node) -> Node {
    node.children = node.children.into_iter().map(rebalance).collect();
    if node.children.len() == 2 && !node.ratio_locked {
        let (first, second) = (
            span(&node.children[0], &node.direction),
            span(&node.children[1], &node.direction),
        );
        node.ratio = first / (first + second);
    }
    node
}

/// Beside the closed leaf: below it in its column, then above it, then the columns to the right, then those to the left.
/// Another column answers its leaf used last.
pub fn next_in_position(
    previous: &Node,
    closed: &str,
    live: &[String],
    history: &[String],
) -> Option<String> {
    let columns: Vec<Vec<String>> = columns(previous).iter().map(leaf_ids).collect();
    let at = columns
        .iter()
        .position(|stack| stack.iter().any(|leaf| leaf == closed))?;
    let position = columns[at].iter().position(|leaf| leaf == closed)?;
    let used_last = |stack: &Vec<String>| {
        let here = |leaf: &&String| live.contains(leaf) && stack.contains(leaf);
        let recent = history.iter().find(here);
        recent
            .or_else(|| stack.iter().find(|leaf| live.contains(leaf)))
            .cloned()
    };
    let (above, below) = (&columns[at][..position], &columns[at][position + 1..]);
    let stacked = below.iter().chain(above.iter().rev());
    stacked
        .into_iter()
        .find(|leaf| live.contains(leaf))
        .cloned()
        .or_else(|| columns[at + 1..].iter().find_map(used_last))
        .or_else(|| columns[..at].iter().rev().find_map(used_last))
}
