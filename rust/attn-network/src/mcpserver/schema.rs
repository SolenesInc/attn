//! The part of JSON Schema that the catalog of tools uses. A schema that asks for more is refused.

use std::collections::BTreeMap;

use attn_rt::golang::{float, quote, zero_if_null};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use crate::json::Raw;

#[derive(Debug)]
pub struct Schema {
    root: Node,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Node {
    #[serde(rename = "type", deserialize_with = "zero_if_null")]
    kind: String,
    #[serde(rename = "description", deserialize_with = "zero_if_null")]
    _description: String,
    #[serde(rename = "format", deserialize_with = "zero_if_null")]
    _format: String,
    #[serde(deserialize_with = "zero_if_null")]
    properties: BTreeMap<String, Node>,
    #[serde(deserialize_with = "zero_if_null")]
    required: Vec<String>,
    additional_properties: Option<bool>,
    items: Option<Box<Node>>,
    min_items: Option<i64>,
    r#enum: Option<Vec<Value>>,
    min_length: Option<i64>,
    max_length: Option<i64>,
    #[serde(deserialize_with = "zero_if_null")]
    pattern: String,
    minimum: Option<f64>,
    #[serde(rename = "$ref", deserialize_with = "zero_if_null")]
    reference: String,
    #[serde(rename = "$defs", deserialize_with = "zero_if_null")]
    defs: BTreeMap<String, Node>,
    #[serde(skip)]
    compiled: Option<Regex>,
}

const DEFS_REF: &str = "#/$defs/";

impl Schema {
    pub fn parse(raw: &Raw) -> Result<Schema, String> {
        let mut root: Node = raw.read_object()?;
        let mut defs = std::mem::take(&mut root.defs);
        let names: Vec<String> = defs
            .keys()
            .map(|name| format!("{DEFS_REF}{name}"))
            .collect();
        root.compile(&names, "root")?;
        for (def, name) in defs.values_mut().zip(&names) {
            def.compile(&names, name)?;
        }
        root.defs = defs;
        Ok(Schema { root })
    }

    pub fn validate(&self, value: &Value) -> Result<(), String> {
        self.check(&self.root, value, "")
    }

    /// Agents send an id that is a number as one. Where the schema asks for text, the number becomes its text.
    pub fn whole_numbers_as_text(&self, arguments: &Raw) -> Raw {
        let Ok(mut fields) = arguments.read::<BTreeMap<String, Raw>>() else {
            return arguments.clone();
        };
        let mut rewritten = false;
        for (name, value) in &mut fields {
            let property = self.root.properties.get(name);
            let is_text = property.is_some_and(|property| property.kind == "string");
            if is_text && value.text().parse::<u64>().is_ok() {
                *value = Raw::of(&value.text());
                rewritten = true;
            }
        }
        if rewritten {
            Raw::of(&fields)
        } else {
            arguments.clone()
        }
    }

    fn check(&self, node: &Node, value: &Value, at: &str) -> Result<(), String> {
        let referred = node.reference.strip_prefix(DEFS_REF);
        let node = referred
            .and_then(|name| self.root.defs.get(name))
            .unwrap_or(node);
        let name = if at.is_empty() { "the arguments" } else { at };
        let kind = &node.kind[..];
        if !kind.is_empty() && !is_of_type(value, kind) {
            return Err(format!(
                "{name} is {}, want {}",
                describe(value),
                article(kind)
            ));
        }
        if let Some(members) = &node.r#enum
            && !members.iter().any(|member| is_same(member, value))
        {
            let members: Vec<String> = members.iter().map(describe).collect();
            return Err(format!(
                "{name} is {}, want one of {}",
                describe(value),
                members.join(", ")
            ));
        }
        match value {
            Value::String(text) => node.check_text(text, name),
            Value::Number(number) => {
                let number = number.as_f64().unwrap_or_default();
                match node.minimum {
                    Some(least) if number < least => Err(format!(
                        "{name} is {}, want at least {}",
                        float(number),
                        float(least)
                    )),
                    _ => Ok(()),
                }
            }
            Value::Array(items) => {
                let least = node.min_items.unwrap_or_default();
                if count(items.len()) < least {
                    return Err(match items.len() {
                        0 => format!("{name} is empty"),
                        held => format!("{name} has {held} items, want at least {least}"),
                    });
                }
                let Some(schema) = &node.items else {
                    return Ok(());
                };
                let mut items = items.iter().enumerate();
                items.try_for_each(|(i, item)| self.check(schema, item, &format!("{at}[{i}]")))
            }
            Value::Object(fields) => self.check_fields(node, fields, at),
            Value::Null | Value::Bool(_) => Ok(()),
        }
    }

    fn check_fields(
        &self,
        node: &Node,
        fields: &serde_json::Map<String, Value>,
        at: &str,
    ) -> Result<(), String> {
        let field = |key: &str| {
            if at.is_empty() {
                key.to_string()
            } else {
                format!("{at}.{key}")
            }
        };
        let mut keys: Vec<&String> = fields.keys().collect();
        keys.sort();
        if node.additional_properties == Some(false)
            && let Some(key) = keys.iter().find(|key| !node.properties.contains_key(**key))
        {
            return Err(format!("{} is not in the input schema", quote(&field(key))));
        }
        if let Some(key) = node.required.iter().find(|key| !fields.contains_key(*key)) {
            return Err(format!("{} is required", quote(&field(key))));
        }
        for key in keys {
            if let Some(property) = node.properties.get(key) {
                self.check(property, &fields[key], &field(key))?;
            }
        }
        Ok(())
    }
}

/// Go reads these as ASCII and the regex crate as Unicode. No schema of the catalog has one.
fn has_class_escape(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
            return true;
        }
    }
    false
}

impl Node {
    fn compile(&mut self, defs: &[String], at: &str) -> Result<(), String> {
        let kind = &self.kind[..];
        if !matches!(
            kind,
            "" | "object" | "array" | "string" | "integer" | "number" | "boolean"
        ) {
            let kind = quote(kind);
            return Err(format!(
                "{at}: type {kind} is not one this validator checks"
            ));
        }
        if !self.reference.is_empty() && !defs.contains(&self.reference) {
            let reference = quote(&self.reference);
            return Err(format!("{at}: $ref {reference} names no entry of $defs"));
        }
        if !self.pattern.is_empty() {
            if has_class_escape(&self.pattern) {
                let pattern = quote(&self.pattern);
                return Err(format!(
                    "{at}: pattern: {pattern} escapes a letter, which this validator does not read"
                ));
            }
            let compiled =
                Regex::new(&self.pattern).map_err(|err| format!("{at}: pattern: {err}"))?;
            self.compiled = Some(compiled);
        }
        for (name, property) in &mut self.properties {
            property.compile(defs, &format!("{at}.{name}"))?;
        }
        match &mut self.items {
            Some(items) => items.compile(defs, &format!("{at}[]")),
            None => Ok(()),
        }
    }

    fn check_text(&self, text: &str, name: &str) -> Result<(), String> {
        let length = count(text.chars().count());
        if let Some(least) = self.min_length
            && length < least
        {
            return Err(match text {
                "" => format!("{name} is empty"),
                _ => format!("{name} has {length} characters, want at least {least}"),
            });
        }
        if let Some(most) = self.max_length
            && length > most
        {
            return Err(format!(
                "{name} has {length} characters, want at most {most}"
            ));
        }
        if let Some(pattern) = &self.compiled
            && !pattern.is_match(text)
        {
            let text = quote(text);
            return Err(format!(
                "{name} is {text}, which does not match {}",
                self.pattern
            ));
        }
        Ok(())
    }
}

fn count(length: usize) -> i64 {
    i64::try_from(length).unwrap_or(i64::MAX)
}

fn is_same(member: &Value, value: &Value) -> bool {
    match (member, value) {
        (Value::Number(one), Value::Number(other)) => one.as_f64() == other.as_f64(),
        _ => member == value,
    }
}

fn is_of_type(value: &Value, kind: &str) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(_) => kind == "boolean",
        Value::String(_) => kind == "string",
        Value::Number(number) => {
            let is_whole = number.as_f64().is_some_and(|number| number.fract() == 0.0);
            kind == "number" || kind == "integer" && is_whole
        }
        Value::Array(_) => kind == "array",
        Value::Object(_) => kind == "object",
    }
}

fn article(kind: &str) -> String {
    match kind {
        "object" | "array" | "integer" => format!("an {kind}"),
        _ => format!("a {kind}"),
    }
}

fn describe(value: &Value) -> String {
    match value {
        Value::Object(_) => "an object".into(),
        Value::Array(_) => "an array".into(),
        Value::Number(number) => json_float(number.as_f64().unwrap_or_default()),
        _ => crate::json::write(value).unwrap_or_default(),
    }
}

/// A float64 as Go's encoding/json writes one.
fn json_float(value: f64) -> String {
    let size = value.abs();
    if value == 0.0 || (1e-6..1e21).contains(&size) {
        return value.to_string();
    }
    let written = format!("{value:e}");
    if size < 1.0 {
        written
    } else {
        written.replace('e', "e+")
    }
}
