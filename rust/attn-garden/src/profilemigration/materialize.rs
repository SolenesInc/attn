use std::collections::{HashMap, HashSet};

use attn_markdown::nested::deep;
use attn_protocol::ProfileErrorCode;
use attn_rt::golang::quote;

use super::groups::desktops_by_id;
use super::{GroupState, Node, Plan, prune};
use crate::layouttree::{self, DEFAULT_SPLIT_RATIO, DIRECTION_VERTICAL, RATIO_MODE_PREFERRED};
use crate::profiles::{self, Desktop, Error, Pane};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub desktops: Vec<Desktop>,
    pub deleted: Vec<String>,
}

struct Materializer<'a, F> {
    live: HashMap<&'a str, &'a GroupState>,
    current: HashMap<&'a str, &'a Desktop>,
    panes: HashMap<&'a str, &'a Pane>,
    claimed: HashSet<String>,
    home_kept: HashSet<String>,
    new_split_id: F,
}

impl<F: FnMut() -> String> Materializer<'_, F> {
    fn tree_of(&self, desktop_id: &str) -> layouttree::Node {
        let desktop = self.current.get(desktop_id);
        desktop.map_or_else(Default::default, |desktop| desktop.tree.clone())
    }

    fn unclaimed(&self, desktop_id: &str) -> HashSet<String> {
        let mut keep = layouttree::leaf_ids(&self.tree_of(desktop_id));
        keep.retain(|id| !self.claimed.contains(id));
        keep.into_iter().collect()
    }

    fn group_tree(&mut self, group_id: &str, destination_id: &str) -> layouttree::Node {
        let Some(state) = self.live.get(group_id) else {
            return layouttree::Node::default();
        };
        if state.group.desktop_id != destination_id {
            return state.tree.clone();
        }
        let mut keep = self.unclaimed(destination_id);
        keep.extend(layouttree::leaf_ids(&state.tree));
        self.home_kept.insert(destination_id.into());
        prune(&self.tree_of(destination_id), &keep)
    }

    fn split(
        &mut self,
        first: layouttree::Node,
        second: layouttree::Node,
        direction: &str,
        ratio: f64,
    ) -> layouttree::Node {
        if layouttree::layout_empty(&first) {
            return second;
        }
        if layouttree::layout_empty(&second) {
            return first;
        }
        layouttree::Node {
            kind: "split".into(),
            split_id: (self.new_split_id)(),
            direction: direction.into(),
            ratio,
            ratio_locked: true,
            ratio_mode: RATIO_MODE_PREFERRED.into(),
            children: vec![first, second].into(),
            ..layouttree::Node::default()
        }
    }

    fn tree(&mut self, node: &Node, destination_id: &str) -> layouttree::Node {
        if !node.group.is_empty() {
            return self.group_tree(&node.group, destination_id);
        }
        let [first, second] = &node.children[..] else {
            return layouttree::Node::default();
        };
        deep(|| {
            let first = self.tree(first, destination_id);
            let second = self.tree(second, destination_id);
            self.split(first, second, &node.direction, node.ratio)
        })
    }

    /// What of the desktop no group claims, unless a group that stayed there took it along.
    fn leftover(&self, desktop_id: &str) -> layouttree::Node {
        if self.home_kept.contains(desktop_id) {
            return layouttree::Node::default();
        }
        prune(&self.tree_of(desktop_id), &self.unclaimed(desktop_id))
    }

    fn final_desktop(&self, existing: Desktop, slot: i64, tree: layouttree::Node) -> Desktop {
        let pane_ids = layouttree::pane_ids(&tree);
        let panes = pane_ids.iter().map(|id| self.panes.get(&id[..]).copied());
        profiles::settle(Desktop {
            shortcut_slot: slot,
            panes: panes
                .map(|pane| pane.cloned().unwrap_or_default())
                .collect(),
            tree: rename_tile_collisions(tree, &mut pane_ids.into_iter().collect()),
            ..existing
        })
    }
}

fn rename_tile_collisions(
    mut node: layouttree::Node,
    taken: &mut HashSet<String>,
) -> layouttree::Node {
    if node.kind == "tile" {
        let mut id = node.tile_id.clone();
        let mut n = 2;
        while !taken.insert(id.clone()) {
            id = format!("{}-{n}", node.tile_id);
            n += 1;
        }
        node.tile_id = id;
        return node;
    }
    deep(|| {
        let children = std::mem::take(&mut node.children).into_iter();
        node.children = children
            .map(|child| rename_tile_collisions(child, taken))
            .collect();
        node
    })
}

/// The desktops that a finished plan leaves, and those that go because nothing stands on them any more.
pub fn materialize(
    plan: &Plan,
    live: &[GroupState],
    current: &[Desktop],
    launch_destinations: &HashSet<String>,
    new_split_id: impl FnMut() -> String,
) -> Result<Outcome, Error> {
    plan.check(live)?;
    let panes = current.iter().flat_map(|desktop| &desktop.panes);
    let claimed = live.iter().map(|state| layouttree::leaf_ids(&state.tree));
    let mut m = Materializer {
        live: live
            .iter()
            .map(|state| (&state.group.id[..], state))
            .collect(),
        current: desktops_by_id(current),
        panes: panes.map(|pane| (&pane.pane_id[..], pane)).collect(),
        claimed: claimed.flatten().collect(),
        home_kept: HashSet::new(),
        new_split_id,
    };
    let mut outcome = Outcome::default();
    for planned in &plan.desktops {
        let id = &planned.desktop_id;
        let mut tree = match &planned.tree {
            Some(tree) => m.tree(tree, id),
            None => layouttree::Node::default(),
        };
        let mut existing = Desktop::default();
        if !id.is_empty() {
            existing = m.current.get(&id[..]).copied().cloned().unwrap_or_default();
            let leftover = m.leftover(id);
            tree = m.split(tree, leftover, DIRECTION_VERTICAL, DEFAULT_SPLIT_RATIO);
        } else if layouttree::layout_empty(&tree) {
            continue;
        }
        let desktop = m.final_desktop(existing, planned.shortcut_slot, tree);
        outcome.desktops.push(desktop);
    }
    for desktop in current {
        let planned = |planned: &super::Desktop| planned.desktop_id == desktop.id;
        if !desktop.id.is_empty() && plan.desktops.iter().any(planned) {
            continue;
        }
        let leftover = m.leftover(&desktop.id);
        if layouttree::layout_empty(&leftover) && !launch_destinations.contains(&desktop.id) {
            outcome.deleted.push(desktop.id.clone());
            continue;
        }
        let kept = m.final_desktop(desktop.clone(), desktop.shortcut_slot, leftover);
        outcome.desktops.push(kept);
    }
    for desktop in &outcome.desktops {
        layouttree::validate(&desktop.tree).map_err(|err| {
            let id = quote(&desktop.id);
            Error::new(
                ProfileErrorCode::Invalid,
                format!("finishing the migration would write an invalid desktop {id}: {err}"),
            )
        })?;
    }
    Ok(outcome)
}
