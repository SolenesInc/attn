use std::collections::{HashMap, HashSet};

use super::{Group, Manifest};
use crate::layouttree;
use crate::profiles::{Desktop, Pane};

/// A group of the manifest with what is left of it on its desktop.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupState {
    pub group: Group,
    pub tree: layouttree::Node,
    pub panes: Vec<Pane>,
}

impl GroupState {
    pub fn leaf_count(&self) -> usize {
        layouttree::leaf_ids(&self.tree).len()
    }
}

pub fn prune(tree: &layouttree::Node, keep: &HashSet<String>) -> layouttree::Node {
    let mut pruned = tree.clone();
    let panes = layouttree::pane_ids(tree).into_iter();
    for id in panes.chain(layouttree::tile_ids(tree)) {
        if !keep.contains(&id) {
            pruned = layouttree::remove(&pruned, &id).unwrap_or(pruned);
        }
    }
    pruned
}

pub(super) fn desktops_by_id(desktops: &[Desktop]) -> HashMap<&str, &Desktop> {
    let by_id = desktops.iter().map(|desktop| (&desktop.id[..], desktop));
    by_id.collect()
}

fn surviving_leaves(group: &Group, source: &Desktop) -> HashSet<String> {
    let mut present = layouttree::leaf_ids(&source.tree);
    present.retain(|id| group.leaf_ids.contains(id));
    present.into_iter().collect()
}

pub fn live_groups(manifest: &Manifest, current: &[Desktop]) -> Vec<GroupState> {
    let by_id = desktops_by_id(current);
    let mut live = Vec::new();
    for group in &manifest.groups {
        let Some(source) = by_id.get(&group.desktop_id[..]) else {
            continue;
        };
        let keep = surviving_leaves(group, source);
        let mut panes = source.panes.clone();
        panes.retain(|pane| keep.contains(&pane.pane_id));
        if !panes.is_empty() {
            live.push(GroupState {
                group: group.clone(),
                tree: prune(&source.tree, &keep),
                panes,
            });
        }
    }
    live
}
