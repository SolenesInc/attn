use std::collections::HashSet;

use super::{DIRECTION_VERTICAL, Node};

#[derive(Clone, Copy)]
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

/// The nearest surviving leaf whose right edge is left of this one and that stands beside a part of it.
pub fn left_neighbour(tree: &Node, leaf_id: &str, surviving: &HashSet<String>) -> Option<String> {
    let leaves = leaf_bounds(tree);
    let (_, current) = leaves.iter().find(|(id, _)| *id == leaf_id)?;
    let mut best: Option<(f64, f64, &str)> = None;
    for (id, candidate) in &leaves {
        if !surviving.contains(*id) || *id == leaf_id {
            continue;
        }
        let gap = current.left - candidate.right;
        let shared = current.bottom.min(candidate.bottom) - current.top.max(candidate.top);
        if gap < 0.0 || shared <= 0.0 {
            continue;
        }
        let middles = (current.top + current.bottom) - (candidate.top + candidate.bottom);
        let found = (gap, middles.abs(), *id);
        if best.is_none_or(|best| found < best) {
            best = Some(found);
        }
    }
    best.map(|(_, _, id)| id.to_owned())
}

fn leaf_bounds(tree: &Node) -> Vec<(&str, Bounds)> {
    let whole = Bounds {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };
    let mut leaves = Vec::new();
    let mut ahead = vec![(tree, whole)];
    while let Some((node, bounds)) = ahead.pop() {
        if node.is_leaf() {
            leaves.push((node.leaf_id(), bounds));
            continue;
        }
        let Some((first, second)) = node.split_in_two() else {
            continue;
        };
        let (mut before, mut after) = (bounds, bounds);
        if node.direction == DIRECTION_VERTICAL {
            before.right = bounds.left + (bounds.right - bounds.left) * node.ratio;
            after.left = before.right;
        } else {
            before.bottom = bounds.top + (bounds.bottom - bounds.top) * node.ratio;
            after.top = before.bottom;
        }
        ahead.extend([(second, after), (first, before)]);
    }
    leaves
}
