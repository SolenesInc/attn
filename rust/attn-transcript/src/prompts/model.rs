use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use attn_rt::gojson;
use attn_rt::golang::quote;
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::content::Files;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub kind: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "gojson::is_default")]
    pub trim_space: bool,
    #[serde(default, skip_serializing_if = "gojson::is_default")]
    pub from: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub field: Field,
    pub test: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub name: String,
    pub node: Node,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Node {
    pub kind: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub id: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub source: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub field: Option<Field>,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub quote: bool,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub verbatim: bool,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub keep_final_newline: bool,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub separator: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub condition: Option<Condition>,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub bindings: Vec<Binding>,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub children: Vec<Node>,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub part: Option<SourcePart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcePart {
    pub marker: String,
    pub index: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: String,
    pub delivery: String,
    pub description: String,
    pub body: Node,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipient {
    pub id: String,
    pub description: String,
    pub events: Vec<Event>,
}

pub type Values<'a> = &'a [(&'a str, &'a str)];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Trace {
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    pub selected: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Trace>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rendered {
    pub recipient: String,
    pub event: String,
    pub delivery: String,
    pub text: String,
    pub trace: Trace,
}

#[derive(Debug)]
pub struct Catalog {
    recipients: Vec<Recipient>,
    templates: BTreeMap<String, String>,
}

static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{([a-zA-Z][a-zA-Z0-9_]*)\}\}").expect("a valid pattern"));

impl Catalog {
    pub fn new(files: &Files, recipients: Vec<Recipient>) -> Result<Catalog, String> {
        let mut catalog = Catalog {
            recipients: Vec::new(),
            templates: BTreeMap::new(),
        };
        let mut ids = HashMap::new();
        let mut seen = BTreeSet::new();
        for recipient in &recipients {
            if recipient.id.is_empty() || !seen.insert(&recipient.id) {
                return Err(format!(
                    "empty or duplicate recipient {}",
                    quote(&recipient.id)
                ));
            }
            let mut events = BTreeSet::new();
            for event in &recipient.events {
                if event.id.is_empty() || event.delivery.is_empty() || !events.insert(&event.id) {
                    let event = quote(&event.id);
                    return Err(format!(
                        "{}: invalid or duplicate event {event}",
                        recipient.id
                    ));
                }
                catalog
                    .validate(files, &event.body, &mut ids, &mut HashMap::new())
                    .map_err(|err| format!("{}/{}: {err}", recipient.id, event.id))?;
            }
        }
        catalog.recipients = recipients;
        for event in catalog.recipients.iter().flat_map(|r| &r.events) {
            for field in node_fields(&event.body) {
                if field.from.is_empty() {
                    continue;
                }
                let (recipient, event) = field.from.split_once('/').ok_or_else(|| {
                    let from = quote(&field.from);
                    format!("input {} has an invalid producer {from}", field.name)
                })?;
                catalog
                    .event(recipient, event)
                    .map_err(|err| format!("input {}: {err}", field.name))?;
            }
        }
        Ok(catalog)
    }

    fn validate<'a>(
        &mut self,
        files: &Files,
        n: &'a Node,
        ids: &mut HashMap<&'a str, &'a str>,
        fields: &mut HashMap<&'a str, &'a Field>,
    ) -> Result<(), String> {
        match &n.kind[..] {
            "text" => return self.validate_text(files, n, ids, fields),
            "input" => {
                let field = n.field.as_ref().ok_or("input needs a field")?;
                return declare(field, "text", fields);
            }
            "compose" | "join" => {}
            "trim" => {
                if n.children.len() != 1 {
                    return Err("trim needs one child".into());
                }
            }
            "when" | "choose" => {
                let want = if n.kind == "choose" { 2 } else { 1 };
                let condition = n.condition.as_ref().filter(|_| n.children.len() == want);
                let condition = condition
                    .ok_or_else(|| format!("{} needs a condition and {want} branches", n.kind))?;
                let kind = match &condition.test[..] {
                    "present" => "text",
                    "enabled" => "flag",
                    test => return Err(format!("unknown condition {}", quote(test))),
                };
                declare(&condition.field, kind, fields)?;
            }
            kind => return Err(format!("unknown node kind {}", quote(kind))),
        }
        for child in &n.children {
            self.validate(files, child, ids, fields)?;
        }
        Ok(())
    }

    fn validate_text<'a>(
        &mut self,
        files: &Files,
        n: &'a Node,
        ids: &mut HashMap<&'a str, &'a str>,
        fields: &mut HashMap<&'a str, &'a Field>,
    ) -> Result<(), String> {
        if n.id.is_empty() || n.source.is_empty() {
            return Err("text needs an identity and source".into());
        }
        if ids.insert(&n.id, &n.source).is_some_and(|s| s != n.source) {
            return Err(format!("conflicting definitions of prompt {}", n.id));
        }
        if !self.templates.contains_key(&n.source) {
            let source = files
                .read(&n.source)
                .ok_or_else(|| format!("{}: open {}: file does not exist", n.id, n.source))?;
            let source = str::from_utf8(source).map_err(|err| format!("{}: {err}", n.source))?;
            self.templates.insert(n.source.clone(), source.to_string());
        }
        let mut source = &self.templates[&n.source][..];
        if let Some(part) = &n.part {
            source = part.of(source).ok_or_else(|| {
                format!(
                    "{}: source part needs one marker and index 0 or 1",
                    n.source
                )
            })?;
        }
        if n.verbatim {
            if !n.bindings.is_empty() {
                return Err(format!(
                    "{}: a verbatim document cannot have bindings",
                    n.id
                ));
            }
            return Ok(());
        }
        let remainder = PLACEHOLDER.replace_all(source, "");
        if remainder.contains("{{") || remainder.contains("}}") {
            return Err(format!(
                "{}: only {{{{name}}}} substitutions are supported",
                n.source
            ));
        }
        let used = PLACEHOLDER.captures_iter(source);
        let mut used: BTreeSet<String> = used.map(|found| found[1].to_string()).collect();
        for binding in &n.bindings {
            if !used.remove(&binding.name) {
                return Err(format!(
                    "{}: unused or duplicate binding {}",
                    n.id, binding.name
                ));
            }
            self.validate(files, &binding.node, ids, fields)?;
        }
        if !used.is_empty() {
            let names: Vec<_> = used.into_iter().collect();
            return Err(format!(
                "{}: missing bindings for {}",
                n.id,
                names.join(", ")
            ));
        }
        Ok(())
    }

    pub fn recipients(&self) -> &[Recipient] {
        &self.recipients
    }

    fn event(&self, recipient_id: &str, event_id: &str) -> Result<&Event, String> {
        let mut recipients = self.recipients.iter();
        let recipient = recipients
            .find(|recipient| recipient.id == recipient_id)
            .ok_or_else(|| format!("unknown recipient {}", quote(recipient_id)))?;
        let mut events = recipient.events.iter();
        events
            .find(|event| event.id == event_id)
            .ok_or_else(|| format!("recipient {recipient_id} has no event {}", quote(event_id)))
    }

    pub fn fields(&self, recipient: &str, event: &str) -> Result<Vec<&Field>, String> {
        Ok(node_fields(&self.event(recipient, event)?.body))
    }

    pub fn render(&self, recipient: &str, event: &str, values: Values) -> Result<Rendered, String> {
        let found = self.event(recipient, event)?;
        let fields = node_fields(&found.body);
        let mut normalized = HashMap::new();
        for (name, value) in values {
            let field = fields.iter().find(|field| field.name == *name);
            let field = field
                .ok_or_else(|| format!("unknown input {} for {recipient}/{event}", quote(name)))?;
            if field.kind == "flag" && !matches!(*value, "true" | "false") {
                return Err(format!("input {name} needs true or false"));
            }
            let value = if field.trim_space {
                value.trim()
            } else {
                value
            };
            normalized.insert(*name, value);
        }
        let trace = self.render_node(&found.body, &normalized, true, "")?;
        Ok(Rendered {
            recipient: recipient.into(),
            event: event.into(),
            delivery: found.delivery.clone(),
            text: trace.text.clone(),
            trace,
        })
    }

    fn render_node(
        &self,
        n: &Node,
        values: &HashMap<&str, &str>,
        selected: bool,
        reason: &str,
    ) -> Result<Trace, String> {
        let mut t = Trace {
            kind: n.kind.clone(),
            id: n.id.clone(),
            source: n.source.clone(),
            selected,
            reason: reason.into(),
            ..Trace::default()
        };
        if n.kind == "input" {
            let field = n.field.as_ref().expect("a validated input has a field");
            t.id = field.name.clone();
            if selected {
                let value = values
                    .get(&field.name[..])
                    .ok_or_else(|| format!("missing input {}", field.name))?;
                t.text = if n.quote {
                    quote(value)
                } else {
                    value.to_string()
                };
            }
            return Ok(t);
        }
        if n.kind == "text" {
            for binding in &n.bindings {
                let child = self
                    .render_node(&binding.node, values, selected, reason)
                    .map_err(|err| format!("{}: {err}", n.id))?;
                t.children.push(child);
            }
            if selected {
                let source = self.text_template(n);
                t.text = match n.verbatim {
                    true => source.into(),
                    false => fill(source, &n.bindings, &t.children),
                };
            }
            return Ok(t);
        }
        let mut matched = None;
        if let Some(condition) = n.condition.as_ref().filter(|_| selected) {
            let name = &condition.field.name;
            let value = values.get(&name[..]).copied().unwrap_or_default();
            let holds = if condition.test == "present" {
                let present = !value.trim().is_empty();
                let is = if present { "present" } else { "empty" };
                t.reason = format!("{name} is {is}");
                present
            } else {
                t.reason = format!("{name} = {}", value == "true");
                value == "true"
            };
            matched = Some(holds);
        }
        if n.kind == "when" {
            t.selected = matched == Some(true);
        }
        let mut parts = Vec::new();
        for (i, node) in n.children.iter().enumerate() {
            let otherwise = n.kind == "choose" && i == 1;
            let active = matched.map_or(selected, |matched| matched != otherwise);
            let child = self.render_node(node, values, active, &t.reason)?;
            if active && (!child.text.is_empty() || n.kind == "join") {
                parts.push(child.text.clone());
            }
            t.children.push(child);
        }
        t.text = match &n.kind[..] {
            "join" => parts.join(&n.separator),
            "trim" => parts.concat().trim().into(),
            _ => parts.join("\n\n"),
        };
        Ok(t)
    }

    pub fn text_template(&self, n: &Node) -> &str {
        let mut source = self.templates.get(&n.source).map_or("", |source| source);
        if let Some(part) = &n.part {
            source = part.of(source).unwrap_or_default();
        }
        if n.keep_final_newline {
            return source;
        }
        source.strip_suffix('\n').unwrap_or(source)
    }

    pub fn sources(&self) -> &BTreeMap<String, String> {
        &self.templates
    }
}

impl SourcePart {
    fn of<'a>(&self, source: &'a str) -> Option<&'a str> {
        let (before, after) = source.split_once(&self.marker)?;
        if self.marker.is_empty() || after.contains(&self.marker) {
            return None;
        }
        match self.index {
            0 => Some(before),
            1 => Some(after),
            _ => None,
        }
    }
}

fn declare<'a>(
    field: &'a Field,
    kind: &str,
    fields: &mut HashMap<&'a str, &'a Field>,
) -> Result<(), String> {
    if field.name.is_empty() || field.kind != kind {
        return Err(format!("{} requires a {kind} input", field.name));
    }
    if fields
        .insert(&field.name, field)
        .is_some_and(|f| f != field)
    {
        return Err(format!("conflicting declarations of input {}", field.name));
    }
    Ok(())
}

fn fill(source: &str, bindings: &[Binding], children: &[Trace]) -> String {
    let filled = PLACEHOLDER.replace_all(source, |found: &regex::Captures| {
        let at = bindings.iter().position(|binding| binding.name == found[1]);
        at.map_or("", |at| &children[at].text).to_string()
    });
    filled.into_owned()
}

pub fn node_fields(body: &Node) -> Vec<&Field> {
    fn visit<'a>(n: &'a Node, by_name: &mut BTreeMap<&'a str, &'a Field>) {
        let condition = n.condition.iter().map(|condition| &condition.field);
        for field in n.field.iter().chain(condition) {
            by_name.insert(&field.name, field);
        }
        let bound = n.bindings.iter().map(|binding| &binding.node);
        for node in bound.chain(&n.children) {
            visit(node, by_name);
        }
    }
    let mut by_name = BTreeMap::new();
    visit(body, &mut by_name);
    by_name.into_values().collect()
}

/// The text around each placeholder, and the placeholders' names.
pub fn split_placeholders(template: &str) -> (Vec<&str>, Vec<&str>) {
    let found = PLACEHOLDER.captures_iter(template);
    let names = found.map(|found| found.get(1).map_or("", |name| name.as_str()));
    (PLACEHOLDER.split(template).collect(), names.collect())
}
