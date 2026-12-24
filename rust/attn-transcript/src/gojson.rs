use std::panic::resume_unwind;
use std::thread;

use attn_rt::golang::tolerant_json;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::Error};
use serde_json::Value;
use serde_json::value::RawValue;

/// A float64 as Go's json.Marshal spells it.
pub fn float(value: f64) -> String {
    let size = value.abs();
    if size != 0.0 && !(1e-6..1e21).contains(&size) {
        let text = format!("{value:e}");
        return match text.contains("e-") {
            true => text,
            false => text.replace('e', "e+"),
        };
    }
    value.to_string()
}

pub fn write_float<S: Serializer>(value: &f64, to: S) -> Result<S::Ok, S::Error> {
    if !value.is_finite() {
        return Err(S::Error::custom(format!(
            "json: unsupported value: {value}"
        )));
    }
    RawValue::from_string(float(*value))
        .map_err(S::Error::custom)?
        .serialize(to)
}

pub fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A line of a file as Go's json.Unmarshal reads it, or None where that fails.
pub fn read<T: DeserializeOwned>(line: &[u8]) -> Option<T> {
    parse(line).ok()
}

pub fn parse<T: DeserializeOwned>(text: &[u8]) -> serde_json::Result<T> {
    let text = tolerant_json(text);
    let opened = text
        .bytes()
        .filter(|byte| matches!(byte, b'{' | b'['))
        .count();
    if opened > MAX_DEPTH && depth(&text) > MAX_DEPTH {
        return Err(serde::de::Error::custom("exceeded max depth"));
    }
    serde_json::from_str(&text)
}

/// Go's json.RawMessage: a part of a line, to read once its shape is known. A null is a value here, and a name that the
/// line leaves out is not.
#[derive(Debug, Default)]
pub struct Raw(Option<Box<RawValue>>);

impl<'de> Deserialize<'de> for Raw {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Raw, D::Error> {
        Box::<RawValue>::deserialize(from).map(|raw| Raw(Some(raw)))
    }
}

impl Raw {
    pub fn text(&self) -> &str {
        self.0.as_deref().map_or("", RawValue::get)
    }

    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }

    pub fn read<T: DeserializeOwned + Default>(&self) -> Option<T> {
        let read: Option<T> = serde_json::from_str(self.text()).ok()?;
        Some(read.unwrap_or_default())
    }

    pub fn list<T: DeserializeOwned + Default>(&self) -> Option<Vec<T>> {
        let items: Vec<Option<T>> = self.read()?;
        Some(items.into_iter().map(Option::unwrap_or_default).collect())
    }
}

/// Structs that Go reads from JSON: a field left out, or null, stays at its zero value, and only an object is one of
/// them. Those after the bar are kept as they are written.
macro_rules! from_json {
    ($($(#[$on:meta])* $seen:vis struct $name:ident {
        $($(#[$of:meta])* $of_seen:vis $field:ident: $kind:ty,)*
        $(| $($(#[$raw_of:meta])* $raw_seen:vis $raw:ident,)*)?
    })*) => {$(
        #[derive(Debug, Default, serde::Deserialize)]
        #[serde(default, remote = "Self")]
        $(#[$on])*
        $seen struct $name {
            $(#[serde(deserialize_with = "attn_rt::golang::zero_if_null")] $(#[$of])* $of_seen $field: $kind,)*
            $($($(#[$raw_of])* $raw_seen $raw: $crate::gojson::Raw,)*)?
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<$name, D::Error> {
                struct Object;

                impl<'de> serde::de::Visitor<'de> for Object {
                    type Value = $name;

                    fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        to.write_str("an object")
                    }

                    fn visit_unit<E>(self) -> Result<$name, E> {
                        Ok($name::default())
                    }

                    fn visit_map<A: serde::de::MapAccess<'de>>(self, fields: A) -> Result<$name, A::Error> {
                        $name::deserialize(serde::de::value::MapAccessDeserializer::new(fields))
                    }
                }

                from.deserialize_any(Object)
            }
        }
    )*};
}
pub(crate) use from_json;

/// The structs of `from_json` that derive `Serialize` too.
macro_rules! to_json {
    ($($name:ident),*) => {$(
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                $name::serialize(self, to)
            }
        }
    )*};
}
pub(crate) use to_json;

/// Go's own limit.
const MAX_DEPTH: usize = 10_000;
/// What any thread's stack has room for.
const SHALLOW: usize = 128;
/// Reading, redacting, writing and dropping MAX_DEPTH levels takes between 16 and 24 MB in a debug build.
const STACK: usize = 128 << 20;

/// What comes of a text's JSON value. None when the text is no JSON or Go refuses it. Deep values recurse on a stack of
/// their own, because one that a thread has no room for ends the process. The caller waits for the thread of that stack.
#[allow(clippy::disallowed_methods)]
pub fn with_value<T: Send>(text: &str, work: impl FnOnce(Value) -> T + Send) -> Option<T> {
    let depth = depth(text);
    if depth > MAX_DEPTH {
        return None;
    }
    let read = || {
        let mut from = serde_json::Deserializer::from_str(text);
        from.disable_recursion_limit();
        let value = Value::deserialize(&mut from).ok()?;
        from.end().ok()?;
        Some(work(value))
    };
    if depth <= SHALLOW {
        return read();
    }
    thread::scope(|scope| {
        let reader = thread::Builder::new().stack_size(STACK);
        let reader = reader.spawn_scoped(scope, read).expect("a thread starts");
        reader.join().unwrap_or_else(|panic| resume_unwind(panic))
    })
}

fn depth(json: &str) -> usize {
    let (mut depth, mut deepest) = (0_usize, 0);
    let (mut in_text, mut escaped) = (false, false);
    for byte in json.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            b'{' | b'[' if !in_text => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' if !in_text => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// A decoded value as Go's json.Marshal writes it, where every number is a float64.
pub struct Decoded<'a>(pub &'a Value);

impl Serialize for Decoded<'_> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Number(number) => write_float(&number.as_f64().unwrap_or_default(), to),
            Value::Array(items) => to.collect_seq(items.iter().map(Decoded)),
            Value::Object(fields) => {
                to.collect_map(fields.iter().map(|(name, value)| (name, Decoded(value))))
            }
            plain => plain.serialize(to),
        }
    }
}
