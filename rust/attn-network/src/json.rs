//! JSON as Go's encoding/json reads and writes it, for messages that other programs send.

use std::collections::BTreeMap;

use attn_rt::golang;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

/// Go's limit. Past it Go refuses the text, and a value kept as `Raw` would leave the next reader one it cannot read.
const MAX_DEPTH: usize = 10_000;

/// Go's json.RawMessage: a value kept as it was sent, or nothing where the field was missing. A null that was sent is kept.
#[derive(Clone, Default)]
pub struct Raw(Option<Box<RawValue>>);

impl Raw {
    pub fn of(value: &impl Serialize) -> Raw {
        let written = write(value).ok();
        Raw(written.and_then(|text| RawValue::from_string(text).ok()))
    }

    /// Empty for a missing value.
    pub fn text(&self) -> &str {
        self.0.as_ref().map_or("", |raw| raw.get())
    }

    pub fn is_missing(&self) -> bool {
        self.0.is_none()
    }

    pub fn read<T: DeserializeOwned + Default>(&self) -> Result<T, String> {
        read(self.text().as_bytes())
    }

    pub fn read_object<T: DeserializeOwned + Default>(&self) -> Result<T, String> {
        read_object(self.text().as_bytes())
    }
}

impl std::fmt::Debug for Raw {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "Raw({})", self.text())
    }
}

impl PartialEq for Raw {
    fn eq(&self, other: &Raw) -> bool {
        self.text() == other.text()
    }
}

impl Serialize for Raw {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(to)
    }
}

impl<'de> Deserialize<'de> for Raw {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Raw, D::Error> {
        Box::<RawValue>::deserialize(from).map(|raw| Raw(Some(raw)))
    }
}

/// Go's json.Unmarshal: a null leaves the zero value.
pub fn read<T: DeserializeOwned + Default>(raw: &[u8]) -> Result<T, String> {
    let text = golang::tolerant_json(raw);
    if depth(text.as_bytes()) > MAX_DEPTH {
        return Err("exceeded max depth".into());
    }
    serde_json::from_str::<Option<T>>(&text)
        .map(Option::unwrap_or_default)
        .map_err(|err| err.to_string())
}

/// `read` into a record. serde would also take a list for one, field by field, and Go refuses it.
pub fn read_object<T: DeserializeOwned + Default>(raw: &[u8]) -> Result<T, String> {
    if raw.trim_ascii_start().starts_with(b"[") {
        return Err("json: cannot unmarshal array into an object".into());
    }
    read(raw)
}

/// Go's json.Decoder: `read_object` of the first value of the text, whatever follows it.
pub fn read_first_object<T: DeserializeOwned + Default>(raw: &[u8]) -> Result<T, String> {
    let text = golang::tolerant_json(raw);
    let mut values = serde_json::Deserializer::from_str(&text).into_iter::<&RawValue>();
    let first = values.next().unwrap_or_else(|| serde_json::from_str(""));
    read_object(first.map_err(|err| err.to_string())?.get().as_bytes())
}

fn depth(json: &[u8]) -> usize {
    let (mut depth, mut deepest) = (0usize, 0);
    let mut bytes = json.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b'"' => {
                while let Some(byte) = bytes.next() {
                    match byte {
                        b'\\' => drop(bytes.next()),
                        b'"' => break,
                        _ => {}
                    }
                }
            }
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// Go's json.Marshal: one line, with what HTML reads as markup escaped, also inside a `Raw`.
pub fn write(value: &impl Serialize) -> Result<String, String> {
    let written = serde_json::to_string(value).map_err(|err| err.to_string())?;
    Ok(golang::compact_json(&written))
}

/// Go's json.MarshalIndent with two spaces.
pub fn write_indented(value: &impl Serialize) -> Result<String, String> {
    let written = serde_json::to_string_pretty(value).map_err(|err| err.to_string())?;
    let mut escaped = String::with_capacity(written.len());
    for c in written.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                escaped += &format!("\\u{:04x}", u32::from(c));
            }
            _ => escaped.push(c),
        }
    }
    Ok(escaped)
}

/// A field of a `record!`.
pub trait Field: Default {
    /// A null leaves the zero value, except in a `Raw`, which keeps it.
    fn read<'de, D: Deserializer<'de>>(from: D) -> Result<Self, D::Error>;

    /// What Go's omitempty leaves out.
    fn is_zero(&self) -> bool;
}

impl Field for Raw {
    fn read<'de, D: Deserializer<'de>>(from: D) -> Result<Raw, D::Error> {
        Raw::deserialize(from)
    }

    fn is_zero(&self) -> bool {
        self.is_missing()
    }
}

macro_rules! fields {
    ($([$($of:ident)?] $type:ty => $zero:expr;)*) => {$(
        impl$(<$of: serde::de::DeserializeOwned>)? Field for $type {
            fn read<'de, D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                golang::zero_if_null(from)
            }

            fn is_zero(&self) -> bool {
                let zero: fn(&$type) -> bool = $zero;
                zero(self)
            }
        }
    )*};
}

fields! {
    [] String => String::is_empty;
    [] bool => |on| !on;
    [] i64 => |n| *n == 0;
    [] f64 => |n| *n == 0.0;
    [T] Vec<T> => Vec::is_empty;
    [T] Option<T> => Option::is_none;
    [T] BTreeMap<String, T> => BTreeMap::is_empty;
}

/// Records whose fields Go reads and writes by name. A missing field and a null read as the zero value, and
/// `skip_serializing_if` after a name is Go's omitempty.
macro_rules! record {
    ($($(#[$about:meta])* $name:ident {
        $($(#[$note:meta])* $field:ident: $type:ty = $json:literal $($omit:ident)?),* $(,)?
    })*) => {$(
        #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
        #[serde(default)]
        $(#[$about])*
        pub struct $name {$(
            $(#[$note])*
            #[serde(rename = $json, deserialize_with = "crate::json::Field::read")]
            $(#[serde($omit = "crate::json::Field::is_zero")])?
            pub $field: $type,
        )*}

        impl crate::json::Field for $name {
            fn read<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                attn_rt::golang::zero_if_null(from)
            }

            fn is_zero(&self) -> bool {
                false
            }
        }
    )*};
}
pub(crate) use record;
