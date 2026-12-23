use std::collections::HashSet;

use rune::{ElementInfo, Runtime};
use serde::{Deserialize, Serialize};

/// An element named the way a person or an assistive tool would: by its key, or by its role
/// and accessible name. A role is the one the accessibility tree prints, as `"list-box-option"`
/// for an option; a name is its label, its text, or the name the tree prints. Of several
/// matching elements, the first that shows wins, else the first; a key with a name matches only
/// while that element carries the name.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Target {
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Role {
        role: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

/// The element a target matched on the last frame, as a pointer would aim at it.
#[derive(Clone, Debug, Serialize)]
pub struct Found {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// x, y, width, height in the window's points.
    pub rect: [f32; 4],
    #[serde(skip)]
    pub(crate) index: usize,
    #[serde(skip)]
    pub(crate) path: String,
    /// The path of the node that draws it: its own, or for a part of a text that Rune
    /// reports as its own element, as a link, that text's.
    #[serde(skip)]
    pub(crate) drawn_by: String,
    #[serde(skip)]
    pub(crate) visible: [f32; 4],
    #[serde(skip)]
    pub(crate) moving: bool,
}

impl Target {
    /// The paths of the elements it names, on the last frame.
    fn named<S>(&self, rt: &Runtime<S>, elements: &[ElementInfo]) -> HashSet<String> {
        let paths = |matching: &dyn Fn(&ElementInfo) -> bool| {
            let matching = elements.iter().filter(|e| matching(e));
            matching.map(|e| e.path.clone()).collect::<HashSet<_>>()
        };
        match self {
            Target::Key { key, name } => paths(&|e| {
                e.key.as_deref() == Some(key)
                    && name.as_ref().is_none_or(|name| {
                        drawn_name(e) == Some(name) || e.accessible_name.as_ref() == Some(name)
                    })
            }),
            Target::Role {
                role,
                name: Some(name),
            } => with_role(rt, role, name),
            Target::Role { role, name: None } => {
                let mut found = paths(&|e| e.accessible_name.is_none() && e.role == role);
                let names: HashSet<&String> = elements
                    .iter()
                    .filter_map(|e| e.accessible_name.as_ref())
                    .collect();
                found.extend(names.into_iter().flat_map(|name| with_role(rt, role, name)));
                found
            }
        }
    }

    /// The live element it names, the first that shows when several do, with whether it or an
    /// ancestor still moves.
    pub fn find<S>(&self, rt: &Runtime<S>) -> Option<Found> {
        let elements = rt.elements();
        let named = self.named(rt, &elements);
        let matching: Vec<usize> = (0..elements.len())
            .filter(|&i| !elements[i].exiting && named.contains(&elements[i].path))
            .collect();
        let shows = |&&i: &&usize| {
            let [_, _, w, h] = elements[i].visible;
            w > 0.0 && h > 0.0
        };
        let index = *matching.iter().find(shows).or(matching.first())?;
        let e = &elements[index];
        let mut moving = e.moving;
        let mut parent = e.parent;
        while let Some(p) = parent {
            moving |= elements[p].moving;
            parent = elements[p].parent;
        }
        let drawn_by = e
            .parent
            .map(|p| &elements[p].path)
            .filter(|text| {
                e.path
                    .strip_prefix(text.as_str())
                    .is_some_and(|rest| rest.starts_with('#'))
            })
            .unwrap_or(&e.path)
            .clone();
        Some(Found {
            key: e.key.clone(),
            role: match self {
                Target::Role { role, .. } => role.clone(),
                Target::Key { .. } => e.role.to_owned(),
            },
            name: e.accessible_name.clone().or_else(|| drawn_name(e).cloned()),
            rect: e.rect,
            index,
            path: e.path.clone(),
            drawn_by,
            visible: e.visible,
            moving,
        })
    }

    /// Which element the pointer at `(x, y)` lands on, by key or path, and whether that is
    /// the found element or inside it, as a press on a button's label presses the button. An
    /// inert layer drawn over its siblings, such as a ring over a tile or a status over the
    /// window, passes the pointer through to the found element among them.
    pub(crate) fn landed<S>(
        rt: &Runtime<S>,
        found: &Found,
        (x, y): (f32, f32),
    ) -> (Option<String>, bool) {
        let Some(picked) = rt.element_at(x, y) else {
            return (None, false);
        };
        if inert_over(rt, picked.path(), &found.drawn_by) && found.drawn_at(rt, (x, y)) {
            return (
                Some(found.key.clone().unwrap_or_else(|| found.path.clone())),
                true,
            );
        }
        let inside = picked.path() == found.drawn_by
            || picked
                .path()
                .strip_prefix(found.drawn_by.as_str())
                .is_some_and(|rest| rest.starts_with('/'));
        (
            Some(picked.key().unwrap_or(picked.path()).to_owned()),
            inside,
        )
    }
}

/// Whether the element the pointer at `(x, y)` lands on still moves, as a tile still sliding
/// back beside a sidebar that has already opened.
pub(crate) fn moving_at<S>(rt: &Runtime<S>, (x, y): (f32, f32)) -> bool {
    let Some(picked) = rt.element_at(x, y) else {
        return false;
    };
    rt.elements()
        .iter()
        .any(|e| e.path == picked.path() && e.moving)
}

/// Whether the element at `path` is part of an inert layer whose parent also holds `under`.
fn inert_over<S>(rt: &Runtime<S>, path: &str, under: &str) -> bool {
    let elements = rt.elements();
    let Some(mut layer) = elements.iter().position(|e| e.path == path) else {
        return false;
    };
    if !elements[layer].inert {
        return false;
    }
    while let Some(parent) = elements[layer].parent.filter(|&p| elements[p].inert) {
        layer = parent;
    }
    elements[layer].parent.is_some_and(|parent| {
        under
            .strip_prefix(elements[parent].path.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn with_role<S>(rt: &Runtime<S>, role: &str, name: &str) -> HashSet<String> {
    let found = rt.find_all_by_role(role, name);
    found.into_iter().map(|e| e.path).collect()
}

fn drawn_name(e: &ElementInfo) -> Option<&String> {
    e.label.as_ref().or(e.text.as_ref())
}

impl Found {
    /// Whether window point `(x, y)` is inside its drawn, clipped box, whatever is drawn above.
    /// A part of a text has no box of its own, and its visible part is already clipped to the
    /// text's.
    pub(crate) fn drawn_at<S>(&self, rt: &Runtime<S>, (x, y): (f32, f32)) -> bool {
        self.drawn_by != self.path || rt.elements_at(x, y).iter().any(|p| p.path() == self.path)
    }

    /// The point `at` (fractions of the box, from its top left) inside the part of it its
    /// ancestors' clips leave visible; none when nothing of it shows.
    pub(crate) fn point(&self, at: (f32, f32)) -> Option<(f32, f32)> {
        let [x, y, w, h] = self.visible;
        (w > 0.0 && h > 0.0).then_some((x + w * at.0, y + h * at.1))
    }
}
