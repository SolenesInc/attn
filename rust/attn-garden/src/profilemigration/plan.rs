use std::collections::{HashMap, HashSet};
use std::mem::take;

use attn_markdown::nested::{Nested, deep};
use attn_protocol::ProfileErrorCode;
use attn_rt::gojson::{self, from_json, is_default, to_json, write_float};
use attn_rt::golang::{self, quote};

use super::groups::desktops_by_id;
use super::{GroupState, Manifest};
use crate::layouttree::{DEFAULT_SPLIT_RATIO, DIRECTION_HORIZONTAL, DIRECTION_VERTICAL};
use crate::profiles::{
    self, Error, FIRST_SHORTCUT_SLOT, LAST_SHORTCUT_SLOT, validate_shortcut_slot,
};

from_json! {
    /// A group, or a split of two nodes.
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Node {
        #[serde(skip_serializing_if = "is_default")]
        pub group: String,
        #[serde(skip_serializing_if = "is_default")]
        pub direction: String,
        #[serde(skip_serializing_if = "is_default", serialize_with = "write_float")]
        pub ratio: f64,
        #[serde(skip_serializing_if = "is_default")]
        pub children: Nested<Vec<Node>>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Desktop {
        pub key: String,
        #[serde(skip_serializing_if = "is_default")]
        pub desktop_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub shortcut_slot: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub tree: Option<Node>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Plan {
        pub desktops: Vec<Desktop>,
    }
}
to_json!(Node, Desktop, Plan);

fn virtual_slot(slot: i64) -> Desktop {
    Desktop {
        key: virtual_slot_key(slot),
        shortcut_slot: slot,
        ..Desktop::default()
    }
}

fn virtual_slot_key(slot: i64) -> String {
    format!("slot-{slot}")
}

/// Every slot in order, then the desktops without one. The last of two that hold one slot stays.
fn in_slot_order(desktops: Vec<Desktop>, missing: impl Fn(i64) -> Desktop) -> Vec<Desktop> {
    let (extras, slotted): (Vec<Desktop>, Vec<Desktop>) = desktops
        .into_iter()
        .partition(|desktop| desktop.shortcut_slot == 0);
    let slotted = slotted.into_iter();
    let mut by_slot: HashMap<i64, Desktop> = slotted
        .map(|desktop| (desktop.shortcut_slot, desktop))
        .collect();
    (FIRST_SHORTCUT_SLOT..=LAST_SHORTCUT_SLOT)
        .map(|slot| by_slot.remove(&slot).unwrap_or_else(|| missing(slot)))
        .chain(extras)
        .collect()
}

pub fn initial_plan(manifest: &Manifest) -> Plan {
    let desktops = manifest.groups.iter().map(|group| Desktop {
        key: group.desktop_id.clone(),
        desktop_id: group.desktop_id.clone(),
        shortcut_slot: group.shortcut_slot,
        tree: Some(Node {
            group: group.id.clone(),
            ..Node::default()
        }),
    });
    Plan {
        desktops: in_slot_order(desktops.collect(), virtual_slot),
    }
}

pub fn encode_plan(plan: &Plan) -> Result<String, String> {
    golang::json(plan).map_err(|err| format!("encoding the migration draft: {err}"))
}

pub fn decode_plan(raw: &str) -> Result<Plan, String> {
    gojson::parse_nested(raw.as_bytes())
        .map_err(|err| format!("the stored migration draft does not decode: {err}"))
}

impl Node {
    fn groups(&self) -> Vec<&str> {
        let mut found = Vec::new();
        let mut ahead = vec![self];
        while let Some(node) = ahead.pop() {
            if node.group.is_empty() {
                ahead.extend(node.children.iter().rev());
            } else {
                found.push(&node.group[..]);
            }
        }
        found
    }

    fn without(mut self, group_id: &str) -> Option<Node> {
        if !self.group.is_empty() {
            return (self.group != group_id).then_some(self);
        }
        deep(|| {
            let children = take(&mut self.children).into_iter();
            let mut kept: Vec<Node> = children
                .filter_map(|child| child.without(group_id))
                .collect();
            if kept.len() < 2 {
                return kept.pop();
            }
            self.children = kept.into();
            Some(self)
        })
    }

    fn check(&self, path: &str) -> Result<(), String> {
        if !self.group.is_empty() {
            return match self.children.is_empty() {
                true => Ok(()),
                false => Err(format!("{path}: group {} has children", self.group)),
            };
        }
        if self.direction != DIRECTION_VERTICAL && self.direction != DIRECTION_HORIZONTAL {
            let direction = quote(&self.direction);
            return Err(format!("{path}: split direction {direction}"));
        }
        if !(self.ratio > 0.0 && self.ratio < 1.0) || self.children.len() != 2 {
            return Err(format!(
                "{path}: a split needs two children and a ratio in (0,1)"
            ));
        }
        deep(|| {
            let mut children = self.children.iter().enumerate();
            children.try_for_each(|(at, child)| child.check(&format!("{path}[{at}]")))
        })
    }
}

fn merge_trees(first: Option<Node>, second: Option<Node>) -> Option<Node> {
    match (first, second) {
        (Some(first), Some(second)) => Some(Node {
            direction: DIRECTION_VERTICAL.into(),
            ratio: DEFAULT_SPLIT_RATIO,
            children: vec![first, second].into(),
            ..Node::default()
        }),
        (first, second) => first.or(second),
    }
}

fn refused(reason: String) -> Result<(), Error> {
    Err(Error::new(ProfileErrorCode::Invalid, reason))
}

impl Plan {
    fn remove(&mut self, group_id: &str) {
        for desktop in &mut self.desktops {
            desktop.tree = desktop.tree.take().and_then(|tree| tree.without(group_id));
        }
        self.desktops
            .retain(|desktop| desktop.shortcut_slot != 0 || desktop.tree.is_some());
    }

    /// The plan without the groups that nothing is left of.
    pub fn retire(&self, live: &[GroupState]) -> Plan {
        let live: HashSet<&str> = live.iter().map(|state| &state.group.id[..]).collect();
        let mut out = self.clone();
        for desktop in &self.desktops {
            for id in desktop.tree.iter().flat_map(Node::groups) {
                if !live.contains(id) {
                    out.remove(id);
                }
            }
        }
        out
    }

    /// The plan for the desktops as they are now: what was planned for one that is gone goes to the desktop that holds its
    /// slot, or to a new one.
    pub fn reconcile(&self, current: &[profiles::Desktop]) -> Plan {
        let by_id = desktops_by_id(current);
        let slotted = current.iter().filter(|desktop| desktop.shortcut_slot != 0);
        let by_slot: HashMap<i64, &String> = slotted
            .map(|desktop| (desktop.shortcut_slot, &desktop.id))
            .collect();
        let mut kept: Vec<Desktop> = Vec::new();
        for mut entry in self.desktops.clone() {
            if let Some(live) = by_id.get(&entry.desktop_id[..]) {
                entry.shortcut_slot = live.shortcut_slot;
            } else if let Some(holder) = by_slot.get(&entry.shortcut_slot) {
                entry.desktop_id = (*holder).clone();
                entry.key = (*holder).clone();
            } else {
                entry.desktop_id = String::new();
                if entry.shortcut_slot != 0 {
                    entry.key = virtual_slot_key(entry.shortcut_slot);
                }
            }
            let planned = kept.iter_mut().find(|planned| {
                !entry.desktop_id.is_empty() && planned.desktop_id == entry.desktop_id
            });
            match planned {
                Some(planned) => planned.tree = merge_trees(planned.tree.take(), entry.tree),
                None => kept.push(entry),
            }
        }
        let missing = |slot| match by_slot.get(&slot) {
            Some(holder) => Desktop {
                key: (*holder).clone(),
                desktop_id: (*holder).clone(),
                shortcut_slot: slot,
                tree: None,
            },
            None => virtual_slot(slot),
        };
        Plan {
            desktops: in_slot_order(kept, missing),
        }
    }

    pub fn check(&self, live: &[GroupState]) -> Result<(), Error> {
        let mut placed: HashMap<&str, &str> = HashMap::new();
        let (mut keys, mut slots) = (HashSet::new(), HashSet::new());
        for desktop in &self.desktops {
            let (key, slot) = (&desktop.key, desktop.shortcut_slot);
            if key.is_empty() || !keys.insert(key) {
                let key = quote(key);
                return refused(format!("draft desktop key {key} is empty or repeated"));
            }
            if slot != 0 {
                validate_shortcut_slot(slot)?;
                if !slots.insert(slot) {
                    return refused(format!("draft holds shortcut slot {slot} twice"));
                }
            }
            let Some(tree) = &desktop.tree else {
                continue;
            };
            if let Err(err) = tree.check(key) {
                return refused(format!("draft tree invalid at {err}"));
            }
            for id in tree.groups() {
                if let Some(previous) = placed.insert(id, key) {
                    return refused(format!("draft places group {id} on {previous} and {key}"));
                }
            }
        }
        let mut all_slots = FIRST_SHORTCUT_SLOT..=LAST_SHORTCUT_SLOT;
        if let Some(slot) = all_slots.find(|slot| !slots.contains(slot)) {
            return refused(format!("draft has no desktop for shortcut slot {slot}"));
        }
        let unplaced = |state: &&GroupState| !placed.contains_key(&state.group.id[..]);
        if let Some(state) = live.iter().find(unplaced) {
            let id = &state.group.id;
            return refused(format!("draft does not place imported group {id}"));
        }
        if placed.len() != live.len() {
            return refused(format!(
                "draft places {} groups but {} are waiting for placement",
                placed.len(),
                live.len()
            ));
        }
        Ok(())
    }
}
