use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use super::{DocError, Result};
use crate::golang::{self, quote};

pub const CREATED_AT: &str = "created_at";
pub const UPDATED_AT: &str = "updated_at";

pub fn is_reserved(field: &str) -> bool {
    field == CREATED_AT || field == UPDATED_AT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    String,
    Number,
    Bool,
}

impl FieldType {
    pub fn name(self) -> &'static str {
        match self {
            FieldType::String => "string",
            FieldType::Number => "number",
            FieldType::Bool => "bool",
        }
    }

    fn affinity(self) -> &'static str {
        match self {
            FieldType::String => "TEXT",
            FieldType::Number => "NUMERIC",
            FieldType::Bool => "INTEGER",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub r#type: FieldType,
}

impl Field {
    pub(super) fn column(&self) -> String {
        column(&self.name)
    }

    pub(super) fn definition(&self) -> String {
        format!(
            "{} {} GENERATED ALWAYS AS (json_extract(body, '$.{}')) VIRTUAL",
            quote_ident(&self.column()),
            self.r#type.affinity(),
            self.name
        )
    }
}

/// The declaration of a collection. Its names were checked when it was made, so they can stand in SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    pub namespace: String,
    pub collection: String,
    pub fields: Vec<Field>,
    /// The fields that can be searched as text.
    pub text: Vec<String>,
}

impl Schema {
    /// Checks a declaration whose field types are still text.
    pub fn declare(
        namespace: &str,
        collection: &str,
        fields: &[(&str, &str)],
        text: &[&str],
    ) -> Result<Schema> {
        let refuse = |what: String| Err(DocError::Other(format!("docstore: {what}")));
        let target = format!("{namespace}/{collection}");
        validate_namespace(namespace)?;
        validate_collection(collection)?;
        let mut declared: Vec<Field> = Vec::with_capacity(fields.len());
        for (name, r#type) in fields {
            if name.is_empty() {
                return refuse(format!("{target} declares a field with no name"));
            }
            if is_reserved(name) {
                return refuse(format!(
                    "{target} declares {}, which is reserved — {CREATED_AT} and {UPDATED_AT} are always queryable and must not be declared",
                    quote(name)
                ));
            }
            if !is_field_name(name) {
                return refuse(format!(
                    "{target} declares field {}, which must start with a letter or _ and contain only letters, digits or _",
                    quote(name)
                ));
            }
            if declared.iter().any(|field| field.name == *name) {
                return refuse(format!("{target} declares field {} twice", quote(name)));
            }
            let known = [FieldType::String, FieldType::Number, FieldType::Bool];
            let Some(r#type) = known.into_iter().find(|known| known.name() == *r#type) else {
                return refuse(format!(
                    "{target} declares field {} with type {}; use string, number or bool",
                    quote(name),
                    quote(r#type)
                ));
            };
            declared.push(Field {
                name: name.to_string(),
                r#type,
            });
        }
        for (at, name) in text.iter().enumerate() {
            if !is_field_name(name) || text[..at].contains(name) {
                return refuse(format!(
                    "{target} has an invalid or repeated text field {}",
                    quote(name)
                ));
            }
        }
        Ok(Schema {
            namespace: namespace.into(),
            collection: collection.into(),
            fields: declared,
            text: text.iter().map(|name| name.to_string()).collect(),
        })
    }

    pub fn target(&self) -> String {
        format!("{}/{}", self.namespace, self.collection)
    }

    pub(super) fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name == name)
    }

    pub(super) fn queryable(&self) -> String {
        let mut names: Vec<&str> = self.fields.iter().map(|field| &field.name[..]).collect();
        names.sort_unstable();
        names.extend([CREATED_AT, UPDATED_AT]);
        names.join(", ")
    }
}

fn is_name_part(text: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    text.bytes().next().is_some_and(plain)
        && text.bytes().all(|b| plain(b) || b == b'-' || b == b'_')
}

fn is_field_name(text: &str) -> bool {
    let letter = |b: u8| b.is_ascii_alphabetic() || b == b'_';
    text.bytes().next().is_some_and(letter) && text.bytes().all(|b| letter(b) || b.is_ascii_digit())
}

pub fn validate_namespace(namespace: &str) -> Result<()> {
    if namespace.is_empty() {
        return Err(DocError::Other(
            "docstore: namespace is required, as owner/name (for example core/garden)".into(),
        ));
    }
    match namespace.split_once('/') {
        Some((owner, name)) if is_name_part(owner) && is_name_part(name) => Ok(()),
        _ => Err(DocError::Other(format!(
            "docstore: namespace {} is not owner/name, where each part is lowercase letters, digits, - or _ (for example core/garden)",
            quote(namespace)
        ))),
    }
}

pub fn validate_collection(collection: &str) -> Result<()> {
    if collection.is_empty() {
        return Err(DocError::Other("docstore: collection is required".into()));
    }
    if !is_name_part(collection) {
        return Err(DocError::Other(format!(
            "docstore: collection {} must be lowercase letters, digits, - or _",
            quote(collection)
        )));
    }
    Ok(())
}

pub fn validate_document_id(id: &str) -> Result<()> {
    if id.is_empty() {
        return Err(DocError::Other("docstore: document id is required".into()));
    }
    let plain = |b: u8| b.is_ascii_alphanumeric();
    if !id.bytes().next().is_some_and(plain) || !id.bytes().all(|b| plain(b) || b".-_".contains(&b))
    {
        return Err(DocError::Other(format!(
            "docstore: document id {} must start alphanumeric and contain only letters, digits, ., - or _",
            quote(id)
        )));
    }
    Ok(())
}

pub fn validate_body(body: &str) -> Result<()> {
    if body.is_empty() {
        return Err(DocError::Other(
            "docstore: document body is required".into(),
        ));
    }
    serde_json::from_str::<serde::de::IgnoredAny>(body).map_err(|err| {
        DocError::Other(format!("docstore: document body is not valid JSON: {err}"))
    })?;
    if let Some(refused) = go_refuses(body) {
        return Err(DocError::Other(format!(
            "docstore: document body is not valid JSON: {refused}"
        )));
    }
    let kind = match body.trim_start().as_bytes()[0] {
        b'{' => return Ok(()),
        b'[' => "[]interface {}",
        b'"' => "string",
        b't' | b'f' => "bool",
        b'n' => "<nil>",
        _ => "float64",
    };
    Err(DocError::Other(format!(
        "docstore: document body must be a JSON object, got {kind}"
    )))
}

/// Go reads every number of a body as a float64 and follows it at most this deep.
const MAX_JSON_DEPTH: usize = 10_000;

/// Why Go would not read this valid JSON. A daemon that stored it would leave Go a document it cannot decode.
fn go_refuses(body: &str) -> Option<String> {
    let bytes = body.as_bytes();
    let (mut at, mut depth) = (0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at += 1;
                while bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'[' | b'{' if depth == MAX_JSON_DEPTH => return Some("exceeded max depth".into()),
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth -= 1,
            b'-' | b'0'..=b'9' => {
                let rest = &body[at..];
                let end = rest.find([',', ']', '}', ' ', '\t', '\r', '\n']);
                let number = &rest[..end.unwrap_or(rest.len())];
                if number.parse().is_ok_and(f64::is_infinite) {
                    return Some(format!(
                        "json: cannot unmarshal number {number} into Go value of type float64"
                    ));
                }
                at += number.len() - 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn column(field: &str) -> String {
    format!("f_{field}")
}

/// The value a filter compares with, as the column of the field holds it.
pub(super) fn bind(
    field: &str,
    kind: Option<FieldType>,
    value: &serde_json::Value,
) -> std::result::Result<Value, String> {
    use serde_json::Value as Json;
    let needs = |want: &str| {
        Err(format!(
            "filter on {} needs a {want} value, got {}",
            quote(field),
            golang::type_and_value(value)
        ))
    };
    match (kind, value) {
        (_, Json::Null) => Err(format!("filter on {} has no value", quote(field))),
        (None, Json::String(text)) => golang::parse_rfc3339(text)
            .map(|at| golang::sortable(at).into())
            .ok_or_else(|| {
                format!(
                    "filter on {} needs an RFC3339 timestamp, got {}",
                    quote(field),
                    quote(text)
                )
            }),
        (None, _) => needs("timestamp or string"),
        (Some(FieldType::String), Json::String(text)) => Ok(text.clone().into()),
        (Some(FieldType::String), _) => needs("string"),
        (Some(FieldType::Number), Json::Number(number)) => {
            Ok(number.as_f64().unwrap_or_default().into())
        }
        (Some(FieldType::Number), _) => needs("number"),
        (Some(FieldType::Bool), Json::Bool(value)) => Ok(i64::from(*value).into()),
        (Some(FieldType::Bool), _) => needs("bool"),
    }
}
