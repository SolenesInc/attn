use attn_markdown::json::Value;
use attn_markdown::nested::{Nested, deep};
use attn_rt::golang::{float, quote, tolerant_text};

use super::manifest::{Error, codes, refused};
use crate::toml_read::Data;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TypeKind {
    #[default]
    String,
    Integer,
    Number,
    Boolean,
    File,
    List,
    Table,
}

impl TypeKind {
    pub fn text(self) -> &'static str {
        match self {
            TypeKind::String => "string",
            TypeKind::Integer => "integer",
            TypeKind::Number => "number",
            TypeKind::Boolean => "boolean",
            TypeKind::File => "file",
            TypeKind::List => "list",
            TypeKind::Table => "table",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub of: Option<Box<Type>>,
    pub fields: Nested<Vec<Field>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub name: String,
    pub optional: bool,
    pub field_type: Type,
}

const TYPE_FORMS: &str = r#""string", "integer", "number", "boolean", "file", a list such as ["string"], or a table of names to types"#;

pub(super) fn parse_type(at: &str, raw: &Data) -> (Type, Vec<String>) {
    match raw {
        Data::String(declared) => {
            let kind = [
                TypeKind::String,
                TypeKind::Integer,
                TypeKind::Number,
                TypeKind::Boolean,
                TypeKind::File,
            ]
            .into_iter()
            .find(|kind| kind.text() == declared);
            match kind {
                Some(kind) => (
                    Type {
                        kind,
                        ..Type::default()
                    },
                    Vec::new(),
                ),
                None => (
                    Type::default(),
                    vec![format!(
                        "{at}: {} is not a type; a type is {TYPE_FORMS}",
                        quote(declared)
                    )],
                ),
            }
        }
        Data::Array(declared) => match declared.as_slice() {
            [item] => list_of(at, item),
            _ => (
                Type::default(),
                vec![format!(
                    "{at}: a list type holds the one type of its items, such as [\"string\"]"
                )],
            ),
        },
        Data::Tables(declared) => match declared.as_slice() {
            [item] => {
                let (of, problems) = parse_table(&format!("{at}[]"), item);
                (list(of), problems)
            }
            _ => (
                Type::default(),
                vec![format!(
                    "{at}: a list type holds the one type of its items, such as [{{ id = \"string\" }}]"
                )],
            ),
        },
        Data::Table(declared) => parse_table(at, declared),
        other => (
            Type::default(),
            vec![format!(
                "{at}: {} is not a type; a type is {TYPE_FORMS}",
                printed(other)
            )],
        ),
    }
}

fn list(of: Type) -> Type {
    Type {
        kind: TypeKind::List,
        of: Some(Box::new(of)),
        fields: Nested::new(),
    }
}

fn list_of(at: &str, item: &Data) -> (Type, Vec<String>) {
    let (of, problems) = deep(|| parse_type(&format!("{at}[]"), item));
    (list(of), problems)
}

fn printed(data: &Data) -> String {
    match data {
        Data::Integer(number) => number.to_string(),
        Data::Float(number) if number.is_nan() => "NaN".into(),
        Data::Float(number) if number.is_infinite() => {
            if *number > 0.0 { "+Inf" } else { "-Inf" }.into()
        }
        Data::Float(number) => float(*number),
        Data::Bool(yes) => yes.to_string(),
        Data::Datetime(when) => when.clone(),
        _ => String::new(),
    }
}

fn parse_table(at: &str, declared: &crate::toml_read::Table) -> (Type, Vec<String>) {
    let mut table = Type {
        kind: TypeKind::Table,
        ..Type::default()
    };
    let mut problems = Vec::new();
    let mut keys: Vec<&String> = declared.0.iter().map(|entry| &entry.name).collect();
    keys.sort();
    for key in keys {
        let (name, optional) = match key.strip_suffix('?') {
            Some(name) => (name, true),
            None => (key.as_str(), false),
        };
        if name.is_empty() {
            problems.push(format!("{at}: a field needs a name"));
            continue;
        }
        if optional && declared.get(name).is_some() {
            problems.push(format!("{at}: give {name} or {name}?, not both"));
            continue;
        }
        let Some(data) = declared.get(key) else {
            continue;
        };
        let (of, bad) = deep(|| parse_type(&format!("{at}.{name}"), data));
        problems.extend(bad);
        table.fields.push(Field {
            name: name.to_owned(),
            optional,
            field_type: of,
        });
    }
    (table, problems)
}

impl Type {
    /// The type as module.toml writes it.
    pub fn declared(&self) -> Value {
        deep(|| match (self.kind, &self.of) {
            (TypeKind::List, Some(of)) => Value::Array(Nested::from(vec![of.declared()])),
            (TypeKind::Table, _) => {
                let fields = self.fields.iter();
                Value::Object(
                    fields
                        .map(|field| (field.written(), field.field_type.declared()))
                        .collect(),
                )
            }
            _ => Value::String(self.kind.text().into()),
        })
    }

    pub(super) fn noun(&self) -> String {
        match self.kind {
            TypeKind::Integer => "an integer".into(),
            TypeKind::List => "a list".into(),
            TypeKind::File => "the path of a file".into(),
            kind => format!("a {}", kind.text()),
        }
    }

    /// Luau writes an empty list as an empty table: where the type wants a list, it is one.
    pub fn with_luau_empty_lists(&self, value: Value) -> Value {
        deep(|| match value {
            Value::Array(mut items) => {
                if let (TypeKind::List, Some(of)) = (self.kind, &self.of) {
                    for item in items.iter_mut() {
                        let held = std::mem::replace(item, Value::Null);
                        *item = of.with_luau_empty_lists(held);
                    }
                }
                Value::Array(items)
            }
            Value::Object(mut given) => {
                if self.kind == TypeKind::List && given.is_empty() {
                    return Value::Array(Nested::new());
                }
                for field in &self.fields {
                    if let Some(item) = given.get_mut(&field.name) {
                        let held = std::mem::replace(item, Value::Null);
                        *item = field.field_type.with_luau_empty_lists(held);
                    }
                }
                Value::Object(given)
            }
            other => other,
        })
    }

    pub fn check_json(&self, at: &str, raw: &[u8]) -> Result<(), Error> {
        let (value, _) = Value::parse_first(&tolerant_text(raw)).map_err(Error::Other)?;
        self.check(at, &value)
    }

    pub fn check(&self, at: &str, value: &Value) -> Result<(), Error> {
        deep(|| match self.kind {
            TypeKind::List => {
                let (Value::Array(items), Some(of)) = (value, &self.of) else {
                    return Err(self.mismatch(at, value));
                };
                for (i, item) in items.iter().enumerate() {
                    of.check(&format!("{at}[{i}]"), item)?;
                }
                Ok(())
            }
            TypeKind::Table => self.check_table(at, value),
            _ if self.holds(value) => Ok(()),
            _ => Err(self.mismatch(at, value)),
        })
    }

    fn check_table(&self, at: &str, value: &Value) -> Result<(), Error> {
        let Value::Object(fields) = value else {
            return Err(self.mismatch(at, value));
        };
        let mut names = Vec::new();
        for field in &self.fields {
            names.push(field.written());
            let Some(given) = fields.get(&field.name) else {
                if field.optional {
                    continue;
                }
                let noun = field.field_type.noun();
                let message = format!("{at}.{} is missing; it must be {noun}", field.name);
                return Err(refused(codes::BAD_VALUE, message).into());
            };
            field
                .field_type
                .check(&format!("{at}.{}", field.name), given)?;
        }
        for name in fields.keys() {
            if self.fields.iter().any(|field| field.name == *name) {
                continue;
            }
            let message = match names.is_empty() {
                true => format!("{at}.{name} is not declared; {at} takes no fields"),
                false => format!(
                    "{at}.{name} is not declared; {at} takes {}",
                    names.join(", ")
                ),
            };
            return Err(refused(codes::BAD_VALUE, message).into());
        }
        Ok(())
    }

    fn mismatch(&self, at: &str, value: &Value) -> Error {
        let message = format!("{at} must be {}, not {}", self.noun(), json_noun(value));
        refused(codes::BAD_VALUE, message).into()
    }

    fn holds(&self, value: &Value) -> bool {
        match self.kind {
            TypeKind::String => matches!(value, Value::String(_)),
            TypeKind::Boolean => matches!(value, Value::Bool(_)),
            TypeKind::Number => number_of(value).is_some(),
            TypeKind::Integer => number_of(value).is_some_and(|number| number == number.trunc()),
            TypeKind::File => value.as_str().is_some() || is_file_of_attn(value),
            TypeKind::List | TypeKind::Table => false,
        }
    }

    pub fn takes_files(&self) -> bool {
        deep(|| {
            self.kind == TypeKind::File
                || self.of.as_ref().is_some_and(|of| of.takes_files())
                || self
                    .fields
                    .iter()
                    .any(|field| field.field_type.takes_files())
        })
    }

    /// Each file in a value of this type, with where it stands.
    pub fn files_in<'a>(&self, at: &str, value: &'a mut Value) -> Vec<(String, &'a mut Value)> {
        deep(|| match (self.kind, value) {
            (TypeKind::File, value) => vec![(at.to_owned(), value)],
            (TypeKind::List, Value::Array(items)) => {
                let of = self.of.as_ref();
                let files = items
                    .iter_mut()
                    .enumerate()
                    .filter_map(|(i, item)| Some(of?.files_in(&format!("{at}[{i}]"), item)));
                files.flatten().collect()
            }
            (TypeKind::Table, Value::Object(given)) => {
                let files = given.iter_mut().filter_map(|(name, item)| {
                    let field = self.fields.iter().find(|field| field.name == *name)?;
                    Some(field.field_type.files_in(&format!("{at}.{name}"), item))
                });
                files.flatten().collect()
            }
            _ => Vec::new(),
        })
    }
}

/// Whether the value is a file as attn gives one to a module: `{ path, machine? }`.
fn is_file_of_attn(value: &Value) -> bool {
    let Some(file) = value.as_object() else {
        return false;
    };
    let is_text = |(name, value): (&String, &Value)| {
        (name == "path" || name == "machine") && value.as_str().is_some()
    };
    file.contains_key("path") && file.iter().all(is_text)
}

impl Field {
    fn written(&self) -> String {
        match self.optional {
            true => format!("{}?", self.name),
            false => self.name.clone(),
        }
    }
}

/// None for a number too large for a double, which Go does not count as one either.
fn number_of(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn json_noun(value: &Value) -> String {
    if let Some(number) = number_of(value) {
        return format!("the number {}", float(number));
    }
    match value {
        Value::Null => "null",
        Value::String(_) => "a string",
        Value::Bool(_) => "a boolean",
        Value::Array(_) => "a list",
        _ => "a table",
    }
    .into()
}
