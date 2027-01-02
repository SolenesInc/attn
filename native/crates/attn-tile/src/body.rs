//! What an asker puts in a dialog beyond its title and text: nodes of ASP, which the screen that
//! draws the dialog draws with `ui.surface({ from = "body" })` and attn reads when the person answers.

use std::collections::BTreeMap;

use attn_values::surface::{self, Given, catalog};
use attn_values::{Bound, Options, Wanted};
use rune_luau::Data;

use crate::store::{Change, Path};

/// The name a dialog's screen draws its body by.
pub(crate) const FROM: &str = "body";

/// What leads the key of each part of the body, as a module and its data name do on a surface.
pub(crate) const DRAWN_FROM: &str = "dialog.body";

/// The command that the person's Return in a field runs.
pub(crate) const ANSWER: &str = "dialog.answer";

/// Where the nodes lie in the store the window's screens share. No module is named with an empty name.
pub(crate) fn path() -> Path {
    vec![String::new(), FROM.to_owned()]
}

/// The nodes of a dialog's body, each checked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    nodes: BTreeMap<String, Data>,
    /// The nodes that hold what the person answers, in the order they are drawn.
    inputs: Vec<Input>,
}

#[derive(Clone, Debug, PartialEq)]
struct Input {
    id: String,
    is_field: bool,
}

const INPUTS: [&str; 3] = ["field", "choice", "check"];

/// The kinds that send something themselves. In a dialog only its own buttons answer.
const SENDERS: [&str; 3] = ["button", "form", "steps"];

type Props = BTreeMap<String, Data>;

impl Body {
    /// The body that an asker's list of nodes describes.
    pub fn of(list: &[Data]) -> Result<Body, String> {
        let mut body = Body::default();
        body.add_all(list, "", 1)?;
        Ok(body)
    }

    /// The body with one more node under the others, which the asker knows to fit.
    pub fn with(mut self, id: &str, kind: &str, props: &Props) -> Result<Body, String> {
        self.add(id, kind, props, "")?;
        Ok(self)
    }

    fn add_all(&mut self, list: &[Data], parent: &str, depth: usize) -> Result<(), String> {
        for (at, node) in list.iter().enumerate() {
            let Data::Map(node) = node else {
                return Err(format!("item {}: is a node {{ id, k, p, c }}", at + 1));
            };
            let text = |name: &str| node.get(name).and_then(Data::as_str).unwrap_or_default();
            let id = text("id");
            if id.is_empty() || id.contains('/') {
                return Err(format!("item {}: id is a name without /", at + 1));
            }
            let about = |why: String| format!("{id}: {why}");
            if let Some(name) = node
                .keys()
                .find(|name| !["id", "k", "p", "c"].contains(&&***name))
            {
                return Err(about(format!("a node takes no {name:?}")));
            }
            let empty = Props::new();
            let props = match node.get("p") {
                None | Some(Data::Nil) => &empty,
                Some(Data::Map(props)) => props,
                Some(Data::List(none)) if none.is_empty() => &empty,
                Some(_) => return Err(about("p is a table of props".to_owned())),
            };
            let children: &[Data] = match node.get("c") {
                None | Some(Data::Nil) => &[],
                Some(Data::List(children)) => children,
                Some(_) => return Err(about("c is a list of nodes".to_owned())),
            };
            self.add(id, text("k"), props, parent).map_err(about)?;
            if children.is_empty() {
                continue;
            }
            if !catalog::named(text("k")).is_some_and(|kind| kind.children) {
                return Err(about(format!("a {} holds no children", text("k"))));
            }
            if depth == crate::surface::MAX_DEPTH {
                return Err(about("is nested too deep".to_owned()));
            }
            self.add_all(children, id, depth + 1)?;
        }
        Ok(())
    }

    fn add(&mut self, id: &str, kind: &str, props: &Props, parent: &str) -> Result<(), String> {
        check(kind, props)?;
        let node = Data::Map(BTreeMap::from([
            ("k".to_owned(), Data::from(kind)),
            ("p".to_owned(), Data::Map(props.clone())),
            ("parent".to_owned(), Data::from(parent)),
            (
                "at".to_owned(),
                Data::from(format!("{:08}", self.nodes.len())),
            ),
        ]));
        if self.nodes.insert(id.to_owned(), node).is_some() {
            return Err("is given twice".to_owned());
        }
        if INPUTS.contains(&kind) {
            self.inputs.push(Input {
                id: id.to_owned(),
                is_field: kind == "field",
            });
        }
        Ok(())
    }

    /// The field that is all a body asks for, under which whatever is wrong with the answer shows.
    pub fn only_field(&self) -> Option<&str> {
        match &*self.inputs {
            [input] if input.is_field => Some(&input.id),
            _ => None,
        }
    }

    /// Whether the body asks for anything.
    pub fn has_input(&self) -> bool {
        !self.inputs.is_empty()
    }

    pub(crate) fn first(&self) -> Option<&str> {
        self.inputs.first().map(|input| input.id.as_str())
    }

    pub(crate) fn put(&self) -> Change {
        let nodes = BTreeMap::from([("nodes".to_owned(), Data::Map(self.nodes.clone()))]);
        Change::put(path(), Data::Map(nodes))
    }
}

fn check(kind: &str, props: &Props) -> Result<(), String> {
    if SENDERS.contains(&kind) {
        return Err(format!(
            "a {kind} has no place in a dialog, whose own buttons answer"
        ));
    }
    let Some(taken) = catalog::named(kind) else {
        let kinds = catalog::KIND_NAMES.iter();
        let kinds: Vec<&str> = (kinds.copied())
            .filter(|name| !SENDERS.contains(name))
            .collect();
        return Err(format!("k is one of {}, not {kind:?}", kinds.join(", ")));
    };
    if let Some(name) = ["actions", "drop", "keys"]
        .iter()
        .find(|name| props.contains_key(**name))
    {
        return Err(format!(
            "{name}: a node in a dialog runs nothing, the dialog's own buttons answer"
        ));
    }
    let props: Vec<(&str, Given)> = (props.iter())
        .map(|(name, value)| (name.as_str(), given(value)))
        .collect();
    surface::check(taken, &props)
}

fn given(value: &Data) -> Given<'_> {
    match value {
        Data::String(text) => Given::Text(text),
        Data::Bool(_) => Given::Flag,
        Data::List(items) => Given::List(items.iter().map(given).collect()),
        Data::Map(fields) => Given::Map(
            (fields.iter())
                .map(|(name, value)| (name.as_str(), given(value)))
                .collect(),
        ),
        _ => value.as_f64().map_or(Given::Nothing, Given::Number),
    }
}

/// What a field with these `props` takes. Whoever gave the field checked that they make sense.
pub(crate) fn wanted(props: Option<&Props>) -> Wanted {
    let prop = |name: &str| props.and_then(|props| props.get(name));
    let bound = |name| match prop(name)? {
        Data::String(text) => Some(Bound::Text(text)),
        value => value.as_f64().map(Bound::Number),
    };
    let options = Options {
        of: prop("type").and_then(Data::as_str),
        required: matches!(prop("required"), Some(Data::Bool(true))),
        min: bound("min"),
        max: bound("max"),
        value: None,
    };
    options.wanted().unwrap_or_default()
}
