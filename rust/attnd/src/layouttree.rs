use serde::{Deserialize, Serialize};

pub const DIRECTION_VERTICAL: &str = "vertical";
const RATIO_MODE_AUTOMATIC: &str = "automatic";

fn zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Panes and splits only: the slice opens no tiles, so a desktop that holds one refuses to decode.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Node {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pane_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub split_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub direction: String,
    #[serde(skip_serializing_if = "zero")]
    pub ratio: f64,
    #[serde(skip_serializing_if = "zero")]
    pub ratio_locked: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ratio_mode: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
}

pub fn default_layout(pane_id: &str) -> Node {
    Node {
        kind: "pane".into(),
        pane_id: pane_id.into(),
        ..Default::default()
    }
}

pub fn layout_empty(node: &Node) -> bool {
    node.kind.is_empty()
}

pub fn leaf_ids(node: &Node) -> Vec<String> {
    if node.kind == "pane" {
        return vec![node.pane_id.clone()];
    }
    node.children.iter().flat_map(leaf_ids).collect()
}

fn columns(tree: &Node) -> Vec<Node> {
    if layout_empty(tree) {
        return Vec::new();
    }
    if tree.kind == "split" && tree.direction == DIRECTION_VERTICAL && tree.children.len() == 2 {
        return tree.children.iter().flat_map(columns).collect();
    }
    vec![tree.clone()]
}

fn from_columns(mut columns: Vec<Node>) -> Node {
    let Some(mut tree) = columns.pop() else {
        return Node::default();
    };
    let mut wide = 1.0;
    while let Some(column) = columns.pop() {
        wide += 1.0;
        tree = Node {
            kind: "split".into(),
            split_id: format!("split-{}", uuid::Uuid::new_v4()),
            direction: DIRECTION_VERTICAL.into(),
            ratio: 1.0 / wide,
            ratio_mode: RATIO_MODE_AUTOMATIC.into(),
            children: vec![column, tree],
            ..Default::default()
        };
    }
    tree
}

pub fn place_column(tree: &Node, anchor: &str, column: Node) -> Option<Node> {
    let mut row = columns(tree);
    let at = match anchor {
        "" => row.len(),
        anchor => {
            1 + row
                .iter()
                .position(|column| leaf_ids(column).iter().any(|id| id == anchor))?
        }
    };
    row.insert(at, column);
    Some(from_columns(row))
}

pub fn remove(node: &Node, pane_id: &str) -> Node {
    if node.kind == "pane" {
        return if node.pane_id == pane_id {
            Node::default()
        } else {
            node.clone()
        };
    }
    let mut children: Vec<Node> = node
        .children
        .iter()
        .map(|child| remove(child, pane_id))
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

fn span(node: &Node, direction: &str) -> f64 {
    if node.kind == "split" && node.direction == direction {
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
    if node.children.len() == 2 && node.ratio_mode == RATIO_MODE_AUTOMATIC && !node.ratio_locked {
        let (first, second) = (
            span(&node.children[0], &node.direction),
            span(&node.children[1], &node.direction),
        );
        node.ratio = first / (first + second);
    }
    node
}

/// Beside the closed leaf: later in its stack, then earlier, then the columns after it, then before.
pub fn next_in_position(previous: &Node, closed: &str, live: &[String]) -> String {
    let leaves = leaf_ids(previous);
    let Some(at) = leaves.iter().position(|id| id == closed) else {
        return String::new();
    };
    leaves[at + 1..]
        .iter()
        .chain(leaves[..at].iter().rev())
        .find(|id| live.contains(id))
        .cloned()
        .unwrap_or_default()
}
