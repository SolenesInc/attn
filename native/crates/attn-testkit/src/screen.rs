use serde_json::Value;

/// An element a test names the way a person or an assistive tool would: by its key, or by
/// its role and accessible name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Key(String),
    Role { role: String, name: Option<String> },
}

impl Target {
    pub fn key(key: impl Into<String>) -> Target {
        Target::Key(key.into())
    }

    /// Any element with this role, until `name` narrows it.
    pub fn role(role: impl Into<String>) -> Target {
        Target::Role {
            role: role.into(),
            name: None,
        }
    }

    pub fn name(self, name: impl Into<String>) -> Target {
        match self {
            Target::Role { role, .. } => Target::Role {
                role,
                name: Some(name.into()),
            },
            Target::Key(_) => panic!("a key names one element already; name narrows a role"),
        }
    }

    fn matches(&self, node: &Node) -> bool {
        match self {
            Target::Key(key) => node.key.as_deref() == Some(key),
            Target::Role { role, name } => {
                node.role == *role
                    && name
                        .as_ref()
                        .is_none_or(|name| node.name.as_ref() == Some(name))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub role: String,
    pub key: Option<String>,
    pub name: Option<String>,
    pub value: Option<String>,
    pub description: Option<String>,
    /// An outline row's depth, 1 at the top.
    pub level: Option<u64>,
    /// The key of the element inside it that assistive technology treats as current, as a
    /// list's selected row or a document's cursor.
    pub active_descendant: Option<String>,
    /// A text's selection from its anchor to its focus, each as (line, character) counting
    /// from 0; a caret's anchor and focus are equal.
    pub selection: Option<[(u64, u64); 2]>,
    /// What assistive technology hears about the element's state: `focused`, `disabled`,
    /// `checked`, `selected` and the like.
    pub states: Vec<String>,
    /// The key the element shows that presses it, as its keycap reads.
    pub shortcut: Option<String>,
}

impl Node {
    pub fn is(&self, state: &str) -> bool {
        self.states.iter().any(|s| s == state)
    }
}

/// The window's accessibility tree at one moment.
pub struct Screen(pub(crate) Value);

/// Roles a person operates. Each needs a name, or a screen reader says only what it is.
const CONTROLS: [&str; 18] = [
    "button",
    "default-button",
    "link",
    "check-box",
    "radio-button",
    "switch",
    "tab",
    "list-box-option",
    "menu-item",
    "menu-item-check-box",
    "menu-item-radio",
    "tree-item",
    "combo-box",
    "text-input",
    "multiline-text-input",
    "search-input",
    "slider",
    "spin-button",
];

impl Screen {
    /// The window's tree as a screen reader reads it. Panics when a control in it has no
    /// name, since a test, like a person using a screen reader, could not tell it apart.
    pub(crate) fn read(tree: Value) -> Screen {
        let screen = Screen(tree);
        let unnamed: Vec<Node> = screen
            .nodes()
            .into_iter()
            .filter(|n| CONTROLS.contains(&n.role.as_str()))
            .filter(|n| n.name.as_deref().is_none_or(|name| name.trim().is_empty()))
            .collect();
        assert!(
            unnamed.is_empty(),
            "controls with no accessible name: {unnamed:#?}"
        );
        screen
    }

    pub fn find(&self, target: Target) -> Option<Node> {
        self.nodes().into_iter().find(|node| target.matches(node))
    }

    /// The element, or a panic that prints the whole tree.
    pub fn get(&self, target: Target) -> Node {
        self.find(target.clone())
            .unwrap_or_else(|| panic!("no element matches {target:?} on this screen:\n{self}"))
    }

    pub fn all(&self, target: Target) -> Vec<Node> {
        self.nodes()
            .into_iter()
            .filter(|node| target.matches(node))
            .collect()
    }

    /// The element's own children in order, or a panic that prints the whole tree.
    pub fn children(&self, target: Target) -> Vec<Node> {
        self.values()
            .into_iter()
            .find(|value| target.matches(&node(value)))
            .unwrap_or_else(|| panic!("no element matches {target:?} on this screen:\n{self}"))
            .get("children")
            .and_then(Value::as_array)
            .map(|children| children.iter().map(node).collect())
            .unwrap_or_default()
    }

    /// Every element under the element, in reading order, or a panic that prints the whole
    /// tree.
    pub fn descendants(&self, target: Target) -> Vec<Node> {
        let top = self
            .values()
            .into_iter()
            .find(|value| target.matches(&node(value)))
            .unwrap_or_else(|| panic!("no element matches {target:?} on this screen:\n{self}"));
        Screen(top.clone()).nodes().into_iter().skip(1).collect()
    }

    /// Where the element sits in window points, as `[x, y, width, height]`.
    pub fn bounds(&self, target: Target) -> Option<[f32; 4]> {
        let value = self
            .values()
            .into_iter()
            .find(|v| target.matches(&node(v)))?;
        let b = value.get("bounds")?.as_array()?;
        let n = |i: usize| b.get(i).and_then(Value::as_f64).map(|v| v as f32);
        Some([n(0)?, n(1)?, n(2)?, n(3)?])
    }

    /// How far the scroll view `target` has scrolled down, in points.
    pub fn scrolled(&self, target: Target) -> Option<f32> {
        let value = self
            .values()
            .into_iter()
            .find(|v| target.matches(&node(v)))?;
        value.get("scroll")?.get(1)?.as_f64().map(|y| y as f32)
    }

    /// How far the scroll view `target` has scrolled right, in points.
    pub fn scrolled_sideways(&self, target: Target) -> Option<f32> {
        let value = self
            .values()
            .into_iter()
            .find(|v| target.matches(&node(v)))?;
        value.get("scroll")?.get(0)?.as_f64().map(|x| x as f32)
    }

    /// The element that has the keyboard, if any.
    pub fn focused(&self) -> Option<Node> {
        self.nodes().into_iter().find(|node| node.is("focused"))
    }

    /// The option a screen reader hears as current while the keyboard stays in a field or
    /// list: the element the focused one names as its active descendant.
    pub fn active_option(&self) -> Option<Node> {
        let key = self.focused()?.active_descendant?;
        self.find(Target::Key(key))
    }

    /// What the window last told a screen reader through `Tx::announce`: the words, without
    /// the mark that makes the same words said again a change.
    pub fn announced(&self) -> Option<String> {
        let announcer = self.announcer()?;
        let name = announcer.get("name").and_then(Value::as_str)?;
        Some(name.trim_end_matches('\u{200b}').to_owned())
    }

    fn announcer(&self) -> Option<&Value> {
        let last = self.0.get("children")?.as_array()?.last()?;
        is_rune_announcer(last).then_some(last)
    }

    fn nodes(&self) -> Vec<Node> {
        self.values().into_iter().map(node).collect()
    }

    fn values(&self) -> Vec<&Value> {
        let announcer = self.announcer().map(std::ptr::from_ref);
        let mut values = Vec::new();
        let mut stack = vec![&self.0];
        while let Some(value) = stack.pop() {
            if announcer == Some(std::ptr::from_ref(value)) {
                continue;
            }
            values.push(value);
            if let Some(children) = value.get("children").and_then(Value::as_array) {
                stack.extend(children.iter().rev());
            }
        }
        values
    }
}

fn is_rune_announcer(value: &Value) -> bool {
    value.get("role").and_then(Value::as_str) == Some("status")
        && value.get("key").is_none()
        && value.get("children").is_none()
        && value
            .get("bounds")
            .and_then(Value::as_array)
            .is_some_and(|b| {
                b.len() == 4
                    && b[0].as_f64() == Some(0.0)
                    && b[1].as_f64() == Some(0.0)
                    && b[2].as_f64() == Some(1.0)
                    && b[3].as_f64() == Some(1.0)
            })
}

fn node(value: &Value) -> Node {
    let field = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    Node {
        role: field("role").unwrap_or_default(),
        key: field("key"),
        name: field("name"),
        value: field("value"),
        description: field("description"),
        shortcut: field("shortcut"),
        active_descendant: field("activeDescendant"),
        level: value.get("level").and_then(Value::as_u64),
        selection: value
            .get("selection")
            .and_then(Value::as_array)
            .and_then(|s| {
                let n: Vec<u64> = s.iter().filter_map(Value::as_u64).collect();
                let at = |line: u64, c: u64| Some((line.checked_sub(1)?, c));
                Some([at(*n.first()?, *n.get(1)?)?, at(*n.get(2)?, *n.get(3)?)?])
            }),
        states: value
            .get("states")
            .and_then(Value::as_array)
            .map(|states| {
                states
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

impl std::fmt::Display for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            serde_json::to_string_pretty(&self.0).unwrap_or_default()
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Screen, Target};

    #[test]
    fn unnamed_status_target_skips_rune_announcer_while_announced_reads_it() {
        let screen = Screen::read(json!({
            "role": "window",
            "children": [
                {"role": "status", "name": "Saved", "bounds": [12.0, 12.0, 80.0, 20.0]},
                {"role": "status", "name": "Copied\u{200b}", "bounds": [0.0, 0.0, 1.0, 1.0]}
            ]
        }));
        let statuses = screen.all(Target::role("status"));
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].name.as_deref(), Some("Saved"));
        assert_eq!(screen.announced().as_deref(), Some("Copied"));

        let silent = Screen::read(json!({
            "role": "window",
            "children": [
                {"role": "status", "bounds": [0.0, 0.0, 1.0, 1.0]}
            ]
        }));
        assert!(silent.find(Target::role("status")).is_none());
        assert!(silent.announced().is_none());
    }
}
