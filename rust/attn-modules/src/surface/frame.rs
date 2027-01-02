use std::collections::{BTreeMap, HashMap, HashSet};

use attn_markdown::json::{Map, Value};
use attn_markdown::nested::{Nested, deep};
use attn_rt::golang::quote;
use attn_values::{Bound, Options};
use serde::Serialize;

use super::catalog::{self, Kind, Prop, Type};
use super::order::{between, spread};
use super::read::{self, Json, mismatch};
use crate::modules::Change;

/// The parent of a surface's top nodes.
pub const ROOT: &str = "";

// The deepest nesting a surface accepts. The Kanban board peaks at depth 6; attn-tile overflows an 8 MiB stack around
// depth 1,000 (2026-12-20).
pub const MAX_DEPTH: usize = 64;

/// One node as the home keeps it under `<data>/nodes/<id>`: its kind, props, parent and position among its siblings,
/// which sort by position, then id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub kind: String,
    pub props: Option<Map>,
    pub parent: String,
    pub at: String,
}

impl Node {
    pub(super) fn stored(&self) -> Value {
        let text = |name: &str, value: &str| (name.to_string(), Value::String(value.into()));
        let mut out: Map = [
            text("k", &self.kind),
            text("parent", &self.parent),
            text("at", &self.at),
        ]
        .into_iter()
        .collect();
        if let Some(props) = self.props.as_ref().filter(|props| !props.is_empty()) {
            out.insert("p".into(), Value::Object(props.clone()));
        }
        Value::Object(out)
    }
}

/// One op the home did not apply, or one node of a whole surface it left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Refusal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub reason: String,
}

impl Refusal {
    pub(super) fn because(reason: impl Into<String>) -> Refusal {
        Refusal {
            reason: reason.into(),
            ..Refusal::default()
        }
    }

    fn of(id: &str, reason: String) -> Refusal {
        Refusal {
            id: id.into(),
            reason,
            ..Refusal::default()
        }
    }
}

/// One surface's nodes while a frame applies to them.
#[derive(Clone, Debug, Default)]
pub struct Surface {
    pub(super) nodes: BTreeMap<String, Node>,
    kids: HashMap<String, Vec<String>>,
    pub(super) before: HashMap<String, Option<Node>>,
    pub(super) order: Vec<String>,
    strays: BTreeMap<String, Node>,
}

/// A node as a program writes it: `{"id", "k", "p", "c"}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct In {
    pub id: String,
    pub kind: String,
    pub props: Option<Map>,
    pub children: Nested<Vec<In>>,
}

const IN: &str = "surface.In";
const PROPS: &str = "map[string]interface {}";

fn decode_props(
    found: &Json<'_>,
    root: &str,
    path: &str,
    into: &mut Option<Map>,
) -> Result<(), String> {
    match &found.kind {
        read::Kind::Null => *into = None,
        read::Kind::Object(fields) => {
            let map = into.get_or_insert_default();
            for (name, value) in fields {
                map.insert(name.clone(), value.value()?);
            }
        }
        _ => return Err(mismatch(found, root, path, PROPS)),
    }
    Ok(())
}

fn decode_text(found: &Json<'_>, path: &str, into: &mut String) -> Result<(), String> {
    match &found.kind {
        read::Kind::Null => {}
        read::Kind::String(text) => into.clone_from(text),
        _ => return Err(mismatch(found, "In", path, "string")),
    }
    Ok(())
}

fn decode_node(found: &Json<'_>, path: &mut String, into: &mut In) -> Result<(), String> {
    let fields = match &found.kind {
        read::Kind::Null => return Ok(()),
        read::Kind::Object(fields) => fields,
        _ => return Err(mismatch(found, "In", path, IN)),
    };
    let above = path.len();
    for (name, value) in fields {
        path.truncate(above);
        if above > 0 {
            path.push('.');
        }
        path.push_str(name);
        if read::names(name, "id") {
            decode_text(value, path, &mut into.id)?;
        } else if read::names(name, "k") {
            decode_text(value, path, &mut into.kind)?;
        } else if read::names(name, "p") {
            decode_props(value, "In", path, &mut into.props)?;
        } else if read::names(name, "c") {
            match &value.kind {
                read::Kind::Null => into.children = Nested::new(),
                read::Kind::Array(items) => {
                    into.children.truncate(items.len());
                    let list = path.len();
                    for (i, item) in items.iter().enumerate() {
                        if i == into.children.len() {
                            into.children.push(In::default());
                        }
                        path.truncate(list);
                        path.push('.');
                        path.push_str(&i.to_string());
                        let child = &mut into.children[i];
                        deep(|| decode_node(item, path, child))?;
                    }
                }
                _ => return Err(mismatch(value, "In", path, "[]surface.In")),
            }
        } else {
            return Err(format!("json: unknown field {}", quote(name)));
        }
    }
    Ok(())
}

fn in_of(found: &Json<'_>) -> Result<In, String> {
    let mut node = In::default();
    decode_node(found, &mut String::new(), &mut node)?;
    Ok(node)
}

fn good_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("a node's id is empty".into());
    }
    if id.contains('/') {
        return Err(format!("node id {} holds /", quote(id)));
    }
    Ok(())
}

fn name_of(parent: &str) -> &str {
    if parent == ROOT {
        return "the surface";
    }
    parent
}

fn kind_of(name: &str) -> &'static Kind {
    static NONE: Kind = Kind {
        name: "",
        summary: "",
        children: false,
        props: &[],
        events: &[],
        plain: "",
        rune: false,
    };
    catalog::named(name).unwrap_or(&NONE)
}

fn in_height(node: &In) -> usize {
    deep(|| 1 + node.children.iter().map(in_height).max().unwrap_or(0))
}

/// Refuses a node, or a node under it, whose kind or props the catalog does not take, or whose id repeats one of the
/// node's own.
fn check(node: &In, seen: &mut HashSet<String>) -> Result<(), String> {
    good_id(&node.id)?;
    if !seen.insert(node.id.clone()) {
        return Err(format!("node {} is given twice", node.id));
    }
    let Some(kind) = catalog::named(&node.kind) else {
        return Err(format!(
            "node {}: {} is not a kind attn draws: one of {}",
            node.id,
            quote(&node.kind),
            catalog::KIND_NAMES.join(", ")
        ));
    };
    check_props(kind, node.props.as_ref()).map_err(|err| format!("node {}: {err}", node.id))?;
    if !node.children.is_empty() && !kind.children {
        return Err(format!(
            "node {}: a {} holds no children",
            node.id, kind.name
        ));
    }
    for child in &node.children {
        deep(|| check(child, seen))?;
    }
    Ok(())
}

fn check_props(kind: &Kind, props: Option<&Map>) -> Result<(), String> {
    for prop in kind.props {
        if prop.required && !props.is_some_and(|props| props.contains_key(prop.name)) {
            return Err(format!("a {} needs {}", kind.name, prop.name));
        }
    }
    for (name, value) in props.into_iter().flat_map(|props| props.iter()) {
        if name == "actions" {
            check_actions(kind, value)?;
            continue;
        }
        let prop = prop_named(kind, name)
            .ok_or_else(|| format!("a {} takes no prop {name}", kind.name))?;
        check_value(prop, value).map_err(|err| format!("{name}: {err}"))?;
    }
    match (kind.name, props) {
        ("field", Some(props)) => check_typed(props),
        _ => Ok(()),
    }
}

/// Refuses a field whose props make no sense together.
fn check_typed(props: &Map) -> Result<(), String> {
    let bound = |name| {
        let given = props.get(name)?;
        let text = given.as_str().map(Bound::Text);
        text.or_else(|| given.as_f64().map(Bound::Number))
    };
    let options = Options {
        of: props.get("type").and_then(Value::as_str),
        required: false,
        min: bound("min"),
        max: bound("max"),
        value: props.get("value").and_then(Value::as_str),
    };
    options.wanted().map(|_| ())
}

fn prop_named(kind: &Kind, name: &str) -> Option<&'static Prop> {
    let props: &'static [Prop] = kind.props;
    props
        .iter()
        .chain(catalog::COMMON)
        .find(|prop| prop.name == name)
}

fn filled(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.is_empty())
}

fn check_value(prop: &Prop, value: &Value) -> Result<(), String> {
    let refuse = |why: &str| Err(why.to_string());
    match prop.kind {
        Type::Flag if value.as_bool().is_none() => refuse("is true or false"),
        Type::Text if value.as_str().is_none() => refuse("is text"),
        Type::Bound if value.as_f64().is_none() && value.as_str().is_none() => {
            refuse("is a number, or a size such as 300MB")
        }
        Type::Action if !filled(value) => refuse("names an action"),
        Type::Date if !value.as_str().is_some_and(is_day) => refuse("is a day as YYYY-MM-DD"),
        Type::Choice
            if !value
                .as_str()
                .is_some_and(|text| prop.choices.contains(&text)) =>
        {
            Err(format!("is one of {}", prop.choices.join(", ")))
        }
        Type::Keys
            if !value.as_object().is_some_and(|keys| {
                keys.iter()
                    .all(|(key, action)| filled(action) && !key.is_empty())
            }) =>
        {
            refuse("maps each key to the action it runs, such as {\"Backspace\": \"delete\"}")
        }
        Type::TextList => match value.as_array() {
            Some(items) if prop.required && items.is_empty() => refuse("needs at least one entry"),
            Some(items) if items.iter().all(|item| item.as_str().is_some()) => Ok(()),
            _ => refuse("is a list of text"),
        },
        Type::Rows => {
            let texts = |row: &Value| {
                row.as_array()
                    .is_some_and(|cells| cells.iter().all(|cell| cell.as_str().is_some()))
            };
            match value.as_array() {
                Some(rows) if rows.iter().all(texts) => Ok(()),
                _ => refuse("is a list of rows, each a list of text"),
            }
        }
        _ => Ok(()),
    }
}

fn check_actions(kind: &Kind, value: &Value) -> Result<(), String> {
    let actions = value
        .as_object()
        .ok_or_else(|| "actions maps each event to the action it runs".to_string())?;
    for (event, action) in actions {
        if !kind.events.iter().any(|known| known.name == event) {
            let names: Vec<&str> = kind.events.iter().map(|event| event.name).collect();
            if names.is_empty() {
                return Err(format!("a {} has no events", kind.name));
            }
            return Err(format!(
                "a {} has no event {event}: its events are {}",
                kind.name,
                names.join(", ")
            ));
        }
        if !filled(action) {
            return Err(format!("actions.{event} names an action"));
        }
    }
    Ok(())
}

fn non_empty(props: Option<&Map>) -> Option<Map> {
    props.filter(|props| !props.is_empty()).cloned()
}

fn is_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    let number = |from: usize, to: usize| {
        let part = bytes.get(from..to)?;
        part.iter().try_fold(0_u32, |sum, byte| {
            byte.is_ascii_digit()
                .then(|| sum * 10 + u32::from(byte - b'0'))
        })
    };
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (number(0, 4), number(5, 7), number(8, 10)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// Marks the longest run, in order, of present positions that already sort upward: the siblings that keep their position.
fn increasing(ats: &[String]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; ats.len()];
    for (i, at) in ats.iter().enumerate() {
        if at.is_empty() {
            continue;
        }
        let k = tails.partition_point(|tail| ats[*tail] < *at);
        if k > 0 {
            previous[i] = Some(tails[k - 1]);
        }
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut keep = vec![false; ats.len()];
    let mut next = tails.last().copied();
    while let Some(i) = next {
        keep[i] = true;
        next = previous[i];
    }
    keep
}

#[derive(Default)]
struct Sent<'a> {
    refused: Vec<Refusal>,
    wanted: HashMap<&'a str, &'a In>,
    order: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> Sent<'a> {
    fn walk(&mut self, node: &'a In, parent: &'a str, depth: usize) {
        if depth > MAX_DEPTH {
            let reason = format!(
                "node {}: nesting depth {depth} exceeds limit {MAX_DEPTH}",
                node.id
            );
            return self.refused.push(Refusal::of(&node.id, reason));
        }
        let alone = In {
            id: node.id.clone(),
            kind: node.kind.clone(),
            props: node.props.clone(),
            children: Nested::new(),
        };
        if let Err(reason) = check(&alone, &mut HashSet::new()) {
            return self.refused.push(Refusal::of(&node.id, reason));
        }
        if self.wanted.contains_key(node.id.as_str()) {
            let reason = format!("node {} is given twice", node.id);
            return self.refused.push(Refusal::of(&node.id, reason));
        }
        if !node.children.is_empty() && !kind_of(&node.kind).children {
            let reason = format!("node {}: a {} holds no children", node.id, node.kind);
            return self.refused.push(Refusal::of(&node.id, reason));
        }
        self.wanted.insert(&node.id, node);
        self.order.entry(parent).or_default().push(&node.id);
        for child in &node.children {
            self.walk(child, &node.id, depth + 1);
        }
    }
}

impl Surface {
    /// Reads the nodes a surface keeps, the value at `<data>/nodes`. A kept node whose parents do not lead to the top, such
    /// as one under a missing node or in a loop of parents, is a stray: the surface does not hold it, and a whole surface
    /// sent again removes it.
    pub fn load(stored: Option<&Value>) -> Surface {
        let mut s = Surface::default();
        let mut by_parent: HashMap<String, Vec<String>> = HashMap::new();
        for (id, raw) in stored.and_then(Value::as_object).into_iter().flatten() {
            let text = |name: &str| {
                raw.get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            let node = Node {
                kind: text("k"),
                props: raw.get("p").and_then(Value::as_object).cloned(),
                parent: text("parent"),
                at: text("at"),
            };
            if good_id(id).is_ok() {
                by_parent
                    .entry(node.parent.clone())
                    .or_default()
                    .push(id.clone());
            }
            s.strays.insert(id.clone(), node);
        }
        let mut reached = vec![ROOT.to_string()];
        let mut next = 0;
        while next < reached.len() {
            let parent = reached[next].clone();
            next += 1;
            for id in by_parent.remove(&parent).unwrap_or_default() {
                let Some(node) = s.strays.remove(&id) else {
                    continue;
                };
                s.nodes.insert(id.clone(), node);
                s.kids.entry(parent.clone()).or_default().push(id.clone());
                reached.push(id);
            }
        }
        s.sort_all_kids();
        s
    }

    fn sort_all_kids(&mut self) {
        let nodes = &self.nodes;
        for kids in self.kids.values_mut() {
            kids.sort_by(|a, b| (&nodes[a].at, a).cmp(&(&nodes[b].at, b)));
        }
    }

    /// The ids under parent, in order.
    pub fn children(&self, parent: &str) -> &[String] {
        self.kids.get(parent).map_or(&[], Vec::as_slice)
    }

    /// The node id, if the surface holds it.
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    fn touch(&mut self, id: &str) {
        if self.before.contains_key(id) {
            return;
        }
        self.order.push(id.into());
        self.before.insert(id.into(), self.nodes.get(id).cloned());
    }

    fn unlink(&mut self, id: &str) {
        let Some(kids) = self.kids.get_mut(&self.nodes[id].parent) else {
            return;
        };
        if let Some(i) = kids.iter().position(|kid| kid == id) {
            kids.remove(i);
        }
    }

    fn link(&mut self, id: &str) {
        let node = &self.nodes[id];
        let kids = self.kids.entry(node.parent.clone()).or_default();
        let nodes = &self.nodes;
        let i = kids.partition_point(|kid| (&nodes[kid].at, kid.as_str()) <= (&node.at, id));
        kids.insert(i, id.into());
    }

    /// What the frames applied so far change at the data name, as path changes under `<data>/nodes`: a new node whole, and
    /// of a node that stays only the fields that moved.
    pub fn changes(&self, data: &str) -> Vec<Change> {
        let mut changes = Vec::new();
        for id in &self.order {
            let at = |field: Option<&str>| {
                let path = [data, "nodes", id].into_iter().chain(field);
                path.map(str::to_string).collect::<Vec<_>>()
            };
            let was = self.before.get(id).and_then(Option::as_ref);
            match (was, self.nodes.get(id)) {
                (None, None) => {}
                (_, None) => changes.push(Change::remove(at(None))),
                (Some(was), Some(now)) if was.kind == now.kind => {
                    if was.props != now.props {
                        changes.push(match &now.props {
                            Some(props) if !props.is_empty() => {
                                Change::put(at(Some("p")), Value::Object(props.clone()))
                            }
                            _ => Change::remove(at(Some("p"))),
                        });
                    }
                    if was.parent != now.parent {
                        let parent = Value::String(now.parent.clone());
                        changes.push(Change::put(at(Some("parent")), parent));
                    }
                    if was.at != now.at {
                        let position = Value::String(now.at.clone());
                        changes.push(Change::put(at(Some("at")), position));
                    }
                }
                (_, Some(now)) => changes.push(Change::put(at(None), now.stored())),
            }
        }
        changes
    }

    /// Applies each op of a frame in order. An op it refuses changes nothing, and the ops after it still apply.
    pub fn apply(&mut self, ops: &[impl AsRef<[u8]>]) -> Vec<Refusal> {
        let mut refused = Vec::new();
        for (index, raw) in ops.iter().enumerate() {
            if let Err(reason) = self.op(raw.as_ref()) {
                refused.push(Refusal {
                    op: Some(index),
                    ..Refusal::because(reason)
                });
            }
        }
        refused
    }

    fn op(&mut self, raw: &[u8]) -> Result<(), String> {
        let shape = || "an op is a list that starts with add, set, text, move or del".to_string();
        let op = read::whole(raw).ok_or_else(shape)?;
        let read::Kind::Array(parts) = &op.kind else {
            return Err(shape());
        };
        let Some((head, args)) = parts.split_first() else {
            return Err(shape());
        };
        let name = match &head.kind {
            read::Kind::Null => "",
            read::Kind::String(name) => name,
            _ => return Err(shape()),
        };
        let want = match name {
            "add" => 4,
            "set" => 2,
            "text" | "move" => 3,
            "del" => 1,
            _ => {
                return Err(format!(
                    "{} is not an op: one of add, set, text, move or del",
                    quote(name)
                ));
            }
        };
        if args.len() != want {
            return Err(format!(
                "{name} takes {want} values after its name, not {}",
                args.len()
            ));
        }
        let text = |i: usize, what: &str| match &args[i].kind {
            read::Kind::Null => Ok(""),
            read::Kind::String(text) => Ok(text.as_str()),
            _ => Err(format!("{name}: {what} is not text")),
        };
        let id = text(0, "the id")?;
        match name {
            "add" => {
                let parent = text(1, "the parent")?;
                let before = text(2, "before")?;
                let mut node = in_of(&args[3]).map_err(|err| {
                    format!("add {id}: the node is not {{\"id\", \"k\", \"p\", \"c\"}}: {err}")
                })?;
                if node.id.is_empty() {
                    node.id = id.into();
                }
                if node.id != id {
                    return Err(format!("add {id}: the node's id is {}", quote(&node.id)));
                }
                self.add(&node, parent, before)
            }
            "set" => {
                let mut props = Some(Map::new());
                decode_props(&args[1], "", "", &mut props)
                    .map_err(|err| format!("set {id}: the props are not an object: {err}"))?;
                self.set(id, props.unwrap_or_default())
            }
            "text" => {
                let mode = text(1, "the mode")?;
                let value = text(2, "the text")?;
                self.text(id, mode, value)
            }
            "move" => {
                let parent = text(1, "the parent")?;
                let before = text(2, "before")?;
                self.move_node(id, parent, before)
            }
            _ => {
                self.del(id);
                Ok(())
            }
        }
    }

    fn holder(&self, parent: &str) -> Result<(), String> {
        if parent == ROOT {
            return Ok(());
        }
        let node = self
            .nodes
            .get(parent)
            .ok_or_else(|| format!("no node {parent}"))?;
        if !kind_of(&node.kind).children {
            return Err(format!(
                "{parent} is a {}, which holds no children",
                node.kind
            ));
        }
        Ok(())
    }

    /// The position of a node put under parent before the child before, or at the end.
    fn place(&self, parent: &str, before: &str, skip: &str) -> Result<String, String> {
        let kids: Vec<&String> = self
            .children(parent)
            .iter()
            .filter(|id| *id != skip)
            .collect();
        let at = |id: &String| self.nodes[id].at.as_str();
        if before.is_empty() {
            return between(kids.last().map_or("", |last| at(last)), "");
        }
        let i = kids
            .iter()
            .position(|id| *id == before)
            .ok_or_else(|| format!("{before} is not a child of {}", name_of(parent)))?;
        let previous = if i > 0 { at(kids[i - 1]) } else { "" };
        between(previous, at(kids[i]))
    }

    fn depth(&self, id: &str) -> usize {
        let (mut at, mut depth) = (id, 0);
        while at != ROOT && depth <= self.nodes.len() {
            let Some(node) = self.nodes.get(at) else {
                break;
            };
            at = &node.parent;
            depth += 1;
        }
        depth
    }

    fn subtree_height(&self, id: &str) -> usize {
        let children = self.children(id).iter();
        deep(|| {
            1 + children
                .map(|child| self.subtree_height(child))
                .max()
                .unwrap_or(0)
        })
    }

    fn add(&mut self, node: &In, parent: &str, before: &str) -> Result<(), String> {
        good_id(&node.id).map_err(|err| format!("add: {err}"))?;
        let id = &node.id;
        let named = |err: String| format!("add {id}: {err}");
        self.holder(parent).map_err(named)?;
        let depth = self.depth(parent) + in_height(node);
        if depth > MAX_DEPTH {
            return Err(format!(
                "add {id}: nesting depth {depth} exceeds limit {MAX_DEPTH}"
            ));
        }
        check(node, &mut HashSet::new()).map_err(named)?;
        self.clash(node, parent).map_err(named)?;
        if !self.nodes.contains_key(id)
            && !before.is_empty()
            && !self.children(parent).iter().any(|kid| kid == before)
        {
            return Err(format!(
                "add {id}: {before} is not a child of {}",
                name_of(parent)
            ));
        }
        self.put(node, parent, before)
    }

    /// Refuses a node whose id the surface holds with other content, or under another parent.
    fn clash(&self, node: &In, parent: &str) -> Result<(), String> {
        if let Some(held) = self.nodes.get(&node.id)
            && (held.kind != node.kind
                || held.parent != parent
                || non_empty(held.props.as_ref()) != non_empty(node.props.as_ref()))
        {
            return Err(format!("node {} exists with other content", node.id));
        }
        for child in &node.children {
            deep(|| self.clash(child, &node.id))?;
        }
        Ok(())
    }

    fn put(&mut self, node: &In, parent: &str, before: &str) -> Result<(), String> {
        if !self.nodes.contains_key(&node.id) {
            let at = self.place(parent, before, "")?;
            self.touch(&node.id);
            let held = Node {
                kind: node.kind.clone(),
                props: non_empty(node.props.as_ref()),
                parent: parent.into(),
                at,
            };
            self.nodes.insert(node.id.clone(), held);
            self.link(&node.id);
        }
        for child in &node.children {
            deep(|| self.put(child, &node.id, ""))?;
        }
        Ok(())
    }

    pub(super) fn set(&mut self, id: &str, props: Map) -> Result<(), String> {
        let node = self
            .nodes
            .get(id)
            .ok_or_else(|| format!("set: no node {id}"))?;
        let mut merged = node.props.clone().unwrap_or_default();
        for (name, value) in props {
            if value.is_null() {
                merged.remove(&name);
            } else {
                merged.insert(name, value);
            }
        }
        check_props(kind_of(&node.kind), Some(&merged))
            .map_err(|err| format!("set {id}: {err}"))?;
        self.touch(id);
        if let Some(node) = self.nodes.get_mut(id) {
            node.props = (!merged.is_empty()).then_some(merged);
        }
        Ok(())
    }

    fn text(&mut self, id: &str, mode: &str, value: &str) -> Result<(), String> {
        let node = self
            .nodes
            .get(id)
            .ok_or_else(|| format!("text: no node {id}"))?;
        if prop_named(kind_of(&node.kind), "text").is_none() {
            return Err(format!("text {id}: a {} has no text", node.kind));
        }
        let value = match mode {
            "replace" => value.to_string(),
            "append" => {
                let was = node.props.as_ref().and_then(|props| props.get("text"));
                was.and_then(Value::as_str).unwrap_or_default().to_string() + value
            }
            _ => {
                return Err(format!(
                    "text {id}: {} is not append or replace",
                    quote(mode)
                ));
            }
        };
        let props = [("text".to_string(), Value::String(value))];
        self.set(id, props.into_iter().collect())
    }

    fn move_node(&mut self, id: &str, parent: &str, before: &str) -> Result<(), String> {
        let node_parent = match self.nodes.get(id) {
            Some(node) => node.parent.clone(),
            None => return Err(format!("move: no node {id}")),
        };
        self.holder(parent)
            .map_err(|err| format!("move {id}: {err}"))?;
        let (mut at, mut steps) = (parent, 0);
        while at != ROOT {
            let above = self.nodes.get(at);
            let Some(above) = above.filter(|_| at != id && steps <= self.nodes.len()) else {
                return Err(format!("move {id}: {parent} is {id} itself or under it"));
            };
            at = &above.parent;
            steps += 1;
        }
        if before == id {
            if node_parent != parent {
                return Err(format!(
                    "move {id}: {before} is not a child of {}",
                    name_of(parent)
                ));
            }
            return Ok(());
        }
        let depth = self.depth(parent) + self.subtree_height(id);
        if depth > MAX_DEPTH {
            return Err(format!(
                "move {id}: nesting depth {depth} exceeds limit {MAX_DEPTH}"
            ));
        }
        let at = self
            .place(parent, before, id)
            .map_err(|err| format!("move {id}: {err}"))?;
        self.touch(id);
        self.unlink(id);
        if let Some(node) = self.nodes.get_mut(id) {
            (node.parent, node.at) = (parent.into(), at);
        }
        self.link(id);
        Ok(())
    }

    fn del(&mut self, id: &str) {
        if !self.nodes.contains_key(id) {
            return;
        }
        for child in self.children(id).to_vec() {
            deep(|| self.del(&child));
        }
        self.touch(id);
        self.unlink(id);
        self.nodes.remove(id);
        self.kids.remove(id);
    }

    /// Makes the surface the nodes given, a program's whole surface. A node that stays keeps its position while its order
    /// among its siblings did not change, so the frame writes only what moved. A node the catalog does not take is left
    /// out, with the nodes under it.
    pub fn replace(&mut self, raw: &[u8]) -> Vec<Refusal> {
        let shape = || {
            vec![Refusal::because(
                "nodes is a list of the surface's top nodes",
            )]
        };
        let Some(list) = read::whole(raw) else {
            return shape();
        };
        let top: &[Json<'_>] = match &list.kind {
            read::Kind::Null => &[],
            read::Kind::Array(items) => items,
            _ => return shape(),
        };
        let decoded: Vec<Result<In, String>> = top.iter().map(in_of).collect();
        let mut sent = Sent::default();
        for node in &decoded {
            match node {
                Ok(node) => sent.walk(node, ROOT, 1),
                Err(err) => sent.refused.push(Refusal::because(format!(
                    "a node is not {{\"id\", \"k\", \"p\", \"c\"}}: {err}"
                ))),
            }
        }
        let Sent {
            mut refused,
            wanted,
            order,
        } = sent;
        let mut placed_by: Vec<Vec<String>> = Vec::new();
        for (parent, ids) in &order {
            let ats: Vec<String> = ids
                .iter()
                .map(|id| {
                    let held = self.nodes.get(*id).filter(|held| held.parent == *parent);
                    held.map_or(String::new(), |held| held.at.clone())
                })
                .collect();
            let keep = increasing(&ats);
            let mut placed: Vec<String> = Vec::with_capacity(ids.len());
            while placed.len() < ids.len() {
                let i = placed.len();
                if keep[i] {
                    placed.push(ats[i].clone());
                    continue;
                }
                let j = (i..ids.len()).find(|j| keep[*j]).unwrap_or(ids.len());
                let low = placed.last().map_or("", String::as_str);
                let high = ats.get(j).map_or("", String::as_str);
                match spread(low, high, j - i) {
                    Ok(positions) => placed.extend(positions),
                    Err(err) => {
                        let reason = format!(
                            "the surface was not changed: no position fits {} among its siblings: {err}",
                            ids[i]
                        );
                        refused.push(Refusal::of(ids[i], reason));
                        return refused;
                    }
                }
            }
            placed_by.push(placed);
        }
        for (id, stray) in std::mem::take(&mut self.strays) {
            self.order.push(id.clone());
            self.before.insert(id, Some(stray));
        }
        let gone: Vec<String> = self
            .nodes
            .keys()
            .filter(|id| !wanted.contains_key(id.as_str()))
            .cloned()
            .collect();
        for id in gone {
            self.touch(&id);
            self.nodes.remove(&id);
        }
        for ((parent, ids), placed) in order.iter().zip(placed_by) {
            for (id, at) in ids.iter().zip(placed) {
                let node = wanted[id];
                let next = Node {
                    kind: node.kind.clone(),
                    props: non_empty(node.props.as_ref()),
                    parent: (*parent).into(),
                    at,
                };
                if self.nodes.get(*id) == Some(&next) {
                    continue;
                }
                self.touch(id);
                self.nodes.insert((*id).into(), next);
            }
        }
        self.kids.clear();
        for (id, node) in &self.nodes {
            self.kids
                .entry(node.parent.clone())
                .or_default()
                .push(id.clone());
        }
        self.sort_all_kids();
        refused
    }
}
