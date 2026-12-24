use std::collections::HashSet;
use std::mem::take;

use attn_markdown::nested::deep;

use super::{
    ColumnTraits, DIRECTION_HORIZONTAL, DIRECTION_VERTICAL, Node, Placement, RATIO_MODE_AUTOMATIC,
    RATIO_MODE_PREFERRED, find_leaf, find_mut, has_leaf, insert_beside_leaf, is_leaf_with_id,
    leaf_ids, main_leaf_ids, ratio_or_default, rebalance, remove, renamed_to_avoid,
};

pub fn columns(tree: &Node) -> Vec<&Node> {
    let mut columns = Vec::new();
    let mut ahead = vec![tree];
    while let Some(node) = ahead.pop() {
        match &node.children[..] {
            [first, second] if node.kind == "split" && node.direction == DIRECTION_VERTICAL => {
                ahead.extend([second, first]);
            }
            _ if node.kind.is_empty() => {}
            _ => columns.push(node),
        }
    }
    columns
}

pub fn from_columns(mut columns: Vec<Node>, mut new_split_id: impl FnMut() -> String) -> Node {
    let Some(mut tree) = columns.pop() else {
        return Node::default();
    };
    let mut wide = 1.0;
    while let Some(column) = columns.pop() {
        wide += 1.0;
        tree = Node {
            kind: "split".into(),
            split_id: new_split_id(),
            direction: DIRECTION_VERTICAL.into(),
            ratio: 1.0 / wide,
            ratio_mode: RATIO_MODE_AUTOMATIC.into(),
            children: vec![column, tree].into(),
            ..Node::default()
        };
    }
    tree
}

pub fn column_of(tree: &Node, leaf_id: &str) -> Option<usize> {
    let mut columns = columns(tree).into_iter();
    columns.position(|column| has_leaf(column, leaf_id))
}

pub fn same_column(tree: &Node, leaf_id: &str, other_leaf_id: &str) -> bool {
    let at = column_of(tree, leaf_id);
    at.is_some() && at == column_of(tree, other_leaf_id)
}

/// Beside the closed leaf: below it in its column, then above it, then the columns to the right, then those to the left.
/// Another column answers its leaf used last.
pub fn next_in_position(
    previous: &Node,
    leaf_id: &str,
    live: &HashSet<String>,
    history: &[String],
) -> Option<String> {
    let columns = columns(previous);
    let at = column_of(previous, leaf_id)?;
    let stack = leaf_ids(columns[at]);
    let position = stack.iter().position(|id| id == leaf_id)?;
    let below_then_above = stack[position + 1..]
        .iter()
        .chain(stack[..position].iter().rev());
    let used_last = |column: &&Node| most_recently_used_leaf(column, live, history);
    below_then_above
        .into_iter()
        .find(|id| live.contains(*id))
        .cloned()
        .or_else(|| columns[at + 1..].iter().find_map(used_last))
        .or_else(|| columns[..at].iter().rev().find_map(used_last))
}

fn most_recently_used_leaf(
    column: &Node,
    live: &HashSet<String>,
    history: &[String],
) -> Option<String> {
    let mut leaves = leaf_ids(column);
    leaves.retain(|id| live.contains(id));
    let recent = history.iter().find(|id| leaves.contains(id));
    recent.or(leaves.first()).cloned()
}

pub fn set_column_traits(tree: &Node, leaf_id: &str, traits: ColumnTraits) -> Option<Node> {
    let stack = leaf_ids(columns(tree)[column_of(tree, leaf_id)?]);
    let mut next = tree.clone();
    for id in &stack {
        let carried = match *id == stack[0] {
            true => traits,
            false => ColumnTraits::default(),
        };
        if let Some(leaf) = find_mut(&mut next, &is_leaf_with_id(id)) {
            leaf.carry_column_traits(carried);
        }
    }
    Some(next)
}

pub fn column_traits_of(tree: &Node, leaf_id: &str) -> ColumnTraits {
    column_of(tree, leaf_id)
        .and_then(|at| find_leaf(tree, &leaf_ids(columns(tree)[at])[0]))
        .map(Node::column_traits)
        .unwrap_or_default()
}

pub(super) fn take_leaf_from_column(tree: &Node, leaf_id: &str) -> Option<(Node, Node)> {
    let mut leaf = find_leaf(tree, leaf_id)?.clone();
    let shared = |at: usize| leaf_ids(columns(tree)[at]).len() > 1;
    if column_of(tree, leaf_id).is_some_and(shared) {
        leaf.carry_column_traits(ColumnTraits::default());
    }
    Some((remove(tree, leaf_id)?, leaf))
}

/// Beside the column of the anchor, or at the end of the row when no anchor is named. None when no column holds it.
pub fn place_column(
    tree: &Node,
    anchor_leaf_id: &str,
    before: bool,
    column: Node,
    new_split_id: impl FnMut() -> String,
) -> Option<Node> {
    let mut row: Vec<Node> = columns(tree).into_iter().cloned().collect();
    let anchor = match anchor_leaf_id {
        "" if before => 0,
        "" => row.len(),
        anchor if before => column_of(tree, anchor)?,
        anchor => column_of(tree, anchor)? + 1,
    };
    row.insert(anchor, column);
    Some(from_columns(row, new_split_id))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowMove {
    pub leaf_id: String,
    pub anchor_id: String,
    pub whole_column: bool,
    pub direction: String,
    pub before: bool,
    pub ratio: f64,
}

impl RowMove {
    /// What is left of the tree, and what moves.
    fn take(&self, tree: &Node) -> Option<(Node, Node)> {
        if !self.whole_column {
            return take_leaf_from_column(tree, &self.leaf_id);
        }
        let moved = columns(tree)[column_of(tree, &self.leaf_id)?];
        let mut rest = tree.clone();
        for id in leaf_ids(moved) {
            rest = remove(&rest, &id).unwrap_or(rest);
        }
        Some((rest, moved.clone()))
    }

    fn place(
        &self,
        tree: &Node,
        moved: Node,
        mut new_split_id: impl FnMut() -> String,
    ) -> Option<Node> {
        let (anchor, before) = (&self.anchor_id, self.before);
        if self.direction == DIRECTION_HORIZONTAL && !anchor.is_empty() {
            let at = Placement::new(&self.direction, before, &new_split_id(), self.ratio);
            return insert_beside_leaf(tree, anchor, &at, moved);
        }
        place_column(tree, anchor, before, moved, new_split_id)
    }
}

pub fn move_within_row(
    tree: &Node,
    asked: &RowMove,
    new_split_id: impl FnMut() -> String,
) -> Option<Node> {
    if !asked.whole_column && asked.leaf_id == asked.anchor_id {
        return None;
    }
    let (rest, moved) = asked.take(tree)?;
    asked.place(&rest, moved, new_split_id)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MovedLeaf {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowMoveBetweenLayouts {
    pub source_layout: Node,
    pub target_layout: Node,
    pub moved: Vec<MovedLeaf>,
}

pub fn move_between_rows(
    source: &Node,
    target: &Node,
    asked: &RowMove,
    conflict_suffix: &str,
    new_split_id: impl FnMut() -> String,
) -> Option<RowMoveBetweenLayouts> {
    let (rest, column) = asked.take(source)?;
    let mut moved = Vec::new();
    let column = renamed_subtree_to_avoid(target, column, conflict_suffix, &mut moved);
    Some(RowMoveBetweenLayouts {
        source_layout: rest,
        target_layout: asked.place(target, column, new_split_id)?,
        moved,
    })
}

fn renamed_subtree_to_avoid(
    target: &Node,
    mut node: Node,
    conflict_suffix: &str,
    moved: &mut Vec<MovedLeaf>,
) -> Node {
    if node.is_leaf() {
        let from = node.leaf_id().to_owned();
        let renamed = renamed_to_avoid(target, node, conflict_suffix);
        let to = renamed.leaf_id().to_owned();
        moved.push(MovedLeaf { from, to });
        return renamed;
    }
    deep(|| {
        let children = take(&mut node.children).into_iter();
        node.children = children
            .map(|child| renamed_subtree_to_avoid(target, child, conflict_suffix, moved))
            .collect();
        node
    })
}

/// A column as the tiles that stand on each other, each with its part of the height.
#[derive(Default)]
struct Stack {
    items: Vec<(Node, f64)>,
    split_ids: Vec<String>,
    locked: bool,
}

impl Stack {
    fn of(column: &Node) -> Stack {
        let mut stack = Stack::default();
        let mut ahead = vec![(column, 1.0)];
        while let Some((node, height)) = ahead.pop() {
            match node.split_in_two() {
                Some((first, second)) if node.direction == DIRECTION_HORIZONTAL => {
                    stack.split_ids.push(node.split_id.clone());
                    stack.locked |= node.ratio_locked;
                    let ratio = ratio_or_default(node.ratio);
                    ahead.extend([(second, height * (1.0 - ratio)), (first, height * ratio)]);
                }
                _ => stack.items.push((node.clone(), height)),
            }
        }
        stack
    }

    fn into_column(mut self) -> Node {
        let ratio_mode = match self.locked {
            true => RATIO_MODE_PREFERRED,
            false => RATIO_MODE_AUTOMATIC,
        };
        let heights: Vec<f64> = self.items.iter().map(|(_, height)| *height).collect();
        let mut column = self.items.pop().map(|(node, _)| node).unwrap_or_default();
        while let (Some((node, height)), Some(split_id)) = (self.items.pop(), self.split_ids.pop())
        {
            let total = heights[self.items.len()..]
                .iter()
                .fold(0.0, |total, height| total + height);
            column = Node {
                kind: "split".into(),
                split_id,
                direction: DIRECTION_HORIZONTAL.into(),
                ratio: height / total,
                ratio_locked: self.locked,
                ratio_mode: ratio_mode.into(),
                children: vec![node, column].into(),
                ..Node::default()
            };
        }
        column
    }
}

/// Swaps the leaf with the next one in its column that the main window shows.
pub fn move_in_stack(tree: &Node, leaf_id: &str, down: bool) -> Option<Node> {
    let column = columns(tree)[column_of(tree, leaf_id)?];
    let mut stack = Stack::of(column);
    let from = stack
        .items
        .iter()
        .position(|(node, _)| has_leaf(node, leaf_id))?;
    let shown = |at: &usize| !main_leaf_ids(&stack.items[*at].0).is_empty();
    let to = match down {
        true => (from + 1..stack.items.len()).find(shown)?,
        false => (0..from).rev().find(shown)?,
    };
    let traits = column_traits_of(tree, leaf_id);
    stack.items.swap(from, to);
    let mut next = tree.clone();
    let wanted = |node: &Node| node.kind == "split" && node.split_id == column.split_id;
    if let Some(restacked) = find_mut(&mut next, &wanted) {
        *restacked = stack.into_column();
    }
    let next = set_column_traits(&next, leaf_id, traits).unwrap_or(next);
    Some(rebalance(next))
}
