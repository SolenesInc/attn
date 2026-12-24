//! What happens to a seed, whom it rings and what it writes in the log. Go builds and checks this model when it starts.
//! Here it is a table.

mod catalog;
mod entries;
mod interpret;

pub use catalog::*;
pub use entries::{Entry, EntryRule};
pub use interpret::{
    Interpreted, interpret, recipient_eligible, recipients, seed_parties, validate_pending_bell,
};

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use attn_rt::golang;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;

use super::validate_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    CurrentTender,
    CoveringWatchers,
    CoveringTenders,
}

/// Whom the bell of a seed's activity rings.
pub const SEED_PARTIES: [Role; 3] = [
    Role::CurrentTender,
    Role::CoveringWatchers,
    Role::CoveringTenders,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Quiet,
    Ring,
    /// Rings when the event says that it asks for attention.
    RingWhenAsked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Text,
    RequiredText,
    RequiredBool,
}

type Fields = &'static [(&'static str, Shape)];

pub trait Payload: Serialize {
    #[doc(hidden)]
    const FIELDS: PayloadFields;
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct PayloadFields(Fields);

#[derive(Debug, Clone, Copy)]
pub struct Definition {
    pub name: &'static str,
    pub policy: Policy,
    pub entry: EntryRule,
    fields: Fields,
}

/// An event with the payload that it carries.
#[derive(Debug, Clone, Copy)]
pub struct Event<P> {
    pub definition: Definition,
    payload: PhantomData<P>,
}

impl<P: Payload> Event<P> {
    const fn new(name: &'static str, policy: Policy, entry: EntryRule) -> Event<P> {
        Event {
            definition: Definition {
                name,
                policy,
                entry,
                fields: P::FIELDS.0,
            },
            payload: PhantomData,
        }
    }

    pub fn occur(&self, seed_id: &str, payload: &P) -> Result<Occurrence, String> {
        let event = self.definition;
        validate_id(seed_id).map_err(|err| format!("{}: {err}", event.name))?;
        let payload = golang::json(payload).map_err(|err| err.to_string())?;
        event.decode(payload.as_bytes())?;
        Ok(Occurrence {
            event,
            subject: seed_id.into(),
            payload,
        })
    }
}

/// An event that happened to a seed, as the bus carries it.
#[derive(Debug, Clone)]
pub struct Occurrence {
    pub event: Definition,
    pub subject: String,
    pub payload: String,
}

type Values = BTreeMap<&'static str, Value>;

fn text_of<'a>(values: &'a Values, field: &str) -> &'a str {
    values.get(field).and_then(Value::as_str).unwrap_or("")
}

struct Named(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Named {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Named, D::Error> {
        struct Object;

        impl<'de> Visitor<'de> for Object {
            type Value = Named;

            fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
                to.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Named, A::Error> {
                let mut named = Vec::new();
                while let Some(field) = fields.next_entry()? {
                    named.push(field);
                }
                Ok(Named(named))
            }
        }

        from.deserialize_map(Object)
    }
}

impl Definition {
    /// Reads a payload that has exactly this event's fields.
    fn decode(&self, raw: &[u8]) -> Result<Values, String> {
        let name = self.name;
        let raw = golang::tolerant_json(raw);
        if !raw.trim_start().starts_with('{') {
            return Err(format!("{name}: payload must be a JSON object"));
        }
        let mut from = serde_json::Deserializer::from_str(&raw);
        let Named(data) = Named::deserialize(&mut from).map_err(|err| format!("{name}: {err}"))?;
        from.end()
            .map_err(|_| format!("{name}: trailing payload data"))?;
        for (at, (field, _)) in data.iter().enumerate() {
            if data[..at].iter().any(|(before, _)| before == field) {
                return Err(format!("{name}: duplicate field {field}"));
            }
            if !self.fields.iter().any(|(known, _)| known == field) {
                return Err(format!("{name}: unknown field {field}"));
            }
        }
        let mut values = Values::new();
        for (field, shape) in self.fields {
            let given = data.iter().find(|(given, _)| given == field);
            let Some((_, raw)) = given else {
                if *shape == Shape::Text {
                    continue;
                }
                return Err(format!("{name}: missing or null field {field}"));
            };
            let value: Value =
                serde_json::from_str(raw.get()).map_err(|err| format!("{name}/{field}: {err}"))?;
            match (shape, &value) {
                (_, Value::Null) => {
                    return Err(format!("{name}: missing or null field {field}"));
                }
                (Shape::RequiredText, Value::String(text)) if text.trim().is_empty() => {
                    return Err(format!("{name}: empty required field {field}"));
                }
                (Shape::Text | Shape::RequiredText, Value::String(_))
                | (Shape::RequiredBool, Value::Bool(_)) => {}
                (shape, value) => {
                    let wanted = match shape {
                        Shape::RequiredBool => "bool",
                        _ => "string",
                    };
                    return Err(format!(
                        "{name}/{field}: json: cannot unmarshal {} into Go value of type {wanted}",
                        json_kind(value)
                    ));
                }
            }
            values.insert(field, value);
        }
        Ok(values)
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
