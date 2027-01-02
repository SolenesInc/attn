//! What an asker puts in a dialog beyond its title and text: nodes of ASP, which the screen that
//! draws the dialog draws with `ui.surface({ from = "body" })` and attn reads when the person answers.

use std::collections::BTreeMap;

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
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    nodes: BTreeMap<String, Data>,
    ids: Vec<String>,
}

const FIELD: [&str; 8] = [
    "label",
    "placeholder",
    "value",
    "hint",
    "type",
    "required",
    "min",
    "max",
];

impl Body {
    /// The body that an asker's list of nodes describes.
    pub fn of(list: &[Data]) -> Result<Body, String> {
        let mut body = Body {
            nodes: BTreeMap::new(),
            ids: Vec::new(),
        };
        for (at, node) in list.iter().enumerate() {
            let Data::Map(node) = node else {
                return Err(format!("item {}: is a node {{ id, k, p }}", at + 1));
            };
            let text = |name: &str| node.get(name).and_then(Data::as_str).unwrap_or_default();
            let id = text("id");
            if id.is_empty() || id.contains('/') {
                return Err(format!("item {}: id is a name without /", at + 1));
            }
            if let Some(name) = node
                .keys()
                .find(|name| !["id", "k", "p"].contains(&&***name))
            {
                return Err(format!("{id}: a node takes no {name:?}"));
            }
            if text("k") != "field" {
                return Err(format!(
                    "{id}: k is \"field\", the one kind a dialog takes, not {:?}",
                    text("k")
                ));
            }
            let empty = BTreeMap::new();
            let props = match node.get("p") {
                None | Some(Data::Nil) => &empty,
                Some(Data::Map(props)) => props,
                Some(Data::List(none)) if none.is_empty() => &empty,
                Some(_) => return Err(format!("{id}: p is a table of props")),
            };
            body.add(id, props).map_err(|why| format!("{id}: {why}"))?;
        }
        Ok(body)
    }

    /// The body of one field with these `props`.
    pub fn field(id: &str, props: &BTreeMap<String, Data>) -> Result<Body, String> {
        let mut body = Body {
            nodes: BTreeMap::new(),
            ids: Vec::new(),
        };
        body.add(id, props)?;
        Ok(body)
    }

    fn add(&mut self, id: &str, props: &BTreeMap<String, Data>) -> Result<(), String> {
        check(props)?;
        let node = Data::Map(BTreeMap::from([
            ("k".to_owned(), Data::from("field")),
            ("p".to_owned(), Data::Map(props.clone())),
            ("parent".to_owned(), Data::from("")),
            (
                "at".to_owned(),
                Data::from(format!("{:08}", self.ids.len())),
            ),
        ]));
        if self.nodes.insert(id.to_owned(), node).is_some() {
            return Err("is given twice".to_owned());
        }
        self.ids.push(id.to_owned());
        Ok(())
    }

    /// The field of a body that is nothing else, under which whatever is wrong with the answer shows.
    pub fn only_field(&self) -> Option<&str> {
        match &*self.ids {
            [id] => Some(id),
            _ => None,
        }
    }

    pub(crate) fn first(&self) -> Option<&str> {
        self.ids.first().map(String::as_str)
    }

    pub(crate) fn put(&self) -> Change {
        let nodes = BTreeMap::from([("nodes".to_owned(), Data::Map(self.nodes.clone()))]);
        Change::put(path(), Data::Map(nodes))
    }
}

fn check(props: &BTreeMap<String, Data>) -> Result<(), String> {
    for (name, value) in props {
        let fits = match name.as_str() {
            "required" => matches!(value, Data::Bool(_)),
            "min" | "max" => bound(value).is_some(),
            _ => value.as_str().is_some(),
        };
        if name == "actions" {
            return Err(
                "actions: a field in a dialog runs nothing, the dialog's buttons answer".into(),
            );
        }
        if !FIELD.contains(&name.as_str()) {
            return Err(format!("unknown option {name:?}"));
        }
        if !fits {
            return Err(match name.as_str() {
                "required" => "required: is true or false".to_owned(),
                "min" | "max" => format!("{name}: is a number, or a size such as 300MB"),
                _ => format!("{name}: is text"),
            });
        }
    }
    options(Some(props)).wanted().map(|_| ())
}

fn bound(value: &Data) -> Option<Bound<'_>> {
    match value {
        Data::String(text) => Some(Bound::Text(text)),
        _ => value.as_f64().map(Bound::Number),
    }
}

fn options(props: Option<&BTreeMap<String, Data>>) -> Options<'_> {
    let prop = |name: &str| props.and_then(|props| props.get(name));
    Options {
        of: prop("type").and_then(Data::as_str),
        required: matches!(prop("required"), Some(Data::Bool(true))),
        min: prop("min").and_then(bound),
        max: prop("max").and_then(bound),
        value: prop("value").and_then(Data::as_str),
    }
}

/// What a field with these `props` takes. Whoever gave the field checked that they make sense.
pub(crate) fn wanted(props: Option<&BTreeMap<String, Data>>) -> Wanted {
    let options = Options {
        value: None,
        ..options(props)
    };
    options.wanted().unwrap_or_default()
}
