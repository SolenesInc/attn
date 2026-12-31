use std::collections::BTreeMap;
use std::panic::resume_unwind;
use std::thread;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::Error};
use serde_json::Value;
use serde_json::value::RawValue;

use crate::golang::text::equal_fold;
use crate::golang::tolerant_json;

/// A float64 as Go's json.Marshal spells it.
pub fn float(value: f64) -> String {
    let size = value.abs();
    if size != 0.0 && !(1e-6..1e21).contains(&size) {
        let text = scientific(value);
        return match text.contains("e-") {
            true => text,
            false => text.replace('e', "e+"),
        };
    }
    positional(value)
}

/// `{value:e}` with Go's last digit: of two shortest spellings that are equally near, the even one.
pub fn scientific(value: f64) -> String {
    let shortest = format!("{value:e}");
    let Some((mantissa, _)) = shortest.split_once('e') else {
        return shortest;
    };
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).count();
    let even = format!("{value:.*e}", digits - 1);
    match even.parse() == Ok(value) {
        true => even,
        false => shortest,
    }
}

/// `{value}` with the digits of `scientific`.
pub fn positional(value: f64) -> String {
    let text = scientific(value);
    let Some((mantissa, exponent)) = text.split_once('e') else {
        return text;
    };
    let exponent: i32 = exponent.parse().unwrap_or_default();
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(mantissa) => ("-", mantissa),
        None => ("", mantissa),
    };
    let digits = mantissa.replace('.', "");
    let zeros = |count: usize| "0".repeat(count);
    let after_first = exponent.unsigned_abs() as usize;
    if exponent < 0 {
        return format!("{sign}0.{}{digits}", zeros(after_first - 1));
    }
    match digits.split_at_checked(after_first + 1) {
        Some((whole, "")) => format!("{sign}{whole}"),
        Some((whole, part)) => format!("{sign}{whole}.{part}"),
        None => format!("{sign}{digits}{}", zeros(after_first + 1 - digits.len())),
    }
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
    refuse_too_deep(&text)?;
    serde_json::from_str(&text)
}

/// What `from_json` calls the fields of a struct.
pub trait Named {
    const NAMES: &'static [&'static str];
}

/// `parse` for an object that somebody else's program wrote. As in Go, a name may be in any case, and the last of one
/// that is there twice counts. A null is no object, and reads as the zero value.
pub fn parse_in_any_case<T: DeserializeOwned + Named + Default>(
    text: &[u8],
) -> serde_json::Result<T> {
    let text = tolerant_json(text);
    refuse_too_deep(&text)?;
    if !text.trim_start().starts_with('{') {
        return Ok(serde_json::from_str::<Option<T>>(&text)?.unwrap_or_default());
    }
    let Fields(fields) = serde_json::from_str(&text)?;
    let known = |name: &str| {
        let is_exact = T::NAMES.iter().find(|known| **known == name);
        is_exact.or_else(|| T::NAMES.iter().find(|known| equal_fold(known, name)))
    };
    let mut last = BTreeMap::new();
    let mut is_plain = true;
    for (name, value) in &fields {
        if let Some(known) = known(name) {
            is_plain &= *known == name && last.insert(*known, value).is_none();
            last.insert(*known, value);
        }
    }
    match is_plain {
        true => serde_json::from_str(&text),
        false => serde_json::from_str(&serde_json::to_string(&last)?),
    }
}

/// The fields of an object as they are written, with every one of a name.
struct Fields<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Deserialize<'de> for Fields<'de> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Fields<'de>, D::Error> {
        struct Object;

        impl<'de> serde::de::Visitor<'de> for Object {
            type Value = Fields<'de>;

            fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str("an object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Fields<'de>, A::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }

        from.deserialize_map(Object)
    }
}

/// `parse` for a type that can hold itself, to Go's depth. The type has to take more stack for its levels.
pub fn parse_nested<T: DeserializeOwned>(text: &[u8]) -> serde_json::Result<T> {
    let text = tolerant_json(text);
    refuse_too_deep(&text)?;
    let mut from = serde_json::Deserializer::from_str(&text);
    from.disable_recursion_limit();
    let value = T::deserialize(&mut from)?;
    from.end()?;
    Ok(value)
}

fn refuse_too_deep(text: &str) -> serde_json::Result<()> {
    let opened = text
        .bytes()
        .filter(|byte| matches!(byte, b'{' | b'['))
        .count();
    if opened > MAX_DEPTH && depth(text) > MAX_DEPTH {
        return Err(serde::de::Error::custom("exceeded max depth"));
    }
    Ok(())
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
/// them. A field's type may name its own reader with `as "path"`. Those after the bar are kept as they are written.
#[macro_export]
macro_rules! from_json {
    ($($(#[$on:meta])* $seen:vis struct $name:ident { $($fields:tt)* })*) => {$(
        $crate::from_json_fields! { { $(#[$on])* $seen struct $name } {} $($fields)* }
        $crate::from_json_names! { $name {} $($fields)* }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> std::result::Result<$name, D::Error> {
                struct Object;

                impl<'de> serde::de::Visitor<'de> for Object {
                    type Value = $name;

                    fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        to.write_str("an object")
                    }

                    fn visit_unit<E>(self) -> std::result::Result<$name, E> {
                        Ok($name::default())
                    }

                    fn visit_map<A: serde::de::MapAccess<'de>>(self, fields: A) -> std::result::Result<$name, A::Error> {
                        $name::deserialize(serde::de::value::MapAccessDeserializer::new(fields))
                    }
                }

                from.deserialize_any(Object)
            }
        }
    )*};
}
pub use from_json;

#[doc(hidden)]
#[macro_export]
macro_rules! from_json_fields {
    ({ $($head:tt)* } { $($read:tt)* } $(| $($(#[$of:meta])* $seen:vis $raw:ident,)*)?) => {
        #[derive(Debug, Default, serde::Deserialize)]
        #[serde(default, remote = "Self")]
        $($head)* {
            $($read)*
            $($($(#[$of])* $seen $raw: $crate::gojson::Raw,)*)?
        }
    };
    ({ $($head:tt)* } { $($read:tt)* }
        $(#[$of:meta])* $seen:vis $field:ident: $kind:ty as $reader:literal, $($rest:tt)*) => {
        $crate::from_json_fields! { { $($head)* } {
            $($read)*
            #[serde(deserialize_with = $reader)] $(#[$of])* $seen $field: $kind,
        } $($rest)* }
    };
    ({ $($head:tt)* } { $($read:tt)* }
        $(#[$of:meta])* $seen:vis $field:ident: $kind:ty, $($rest:tt)*) => {
        $crate::from_json_fields! { { $($head)* } {
            $($read)*
            #[serde(deserialize_with = "attn_rt::golang::zero_if_null")] $(#[$of])* $seen $field: $kind,
        } $($rest)* }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! from_json_names {
    ($name:ident { $($found:ident)* } $(| $($(#[$of:meta])* $seen:vis $raw:ident,)*)?) => {
        impl $crate::gojson::Named for $name {
            const NAMES: &'static [&'static str] =
                &[$(stringify!($found),)* $($(stringify!($raw),)*)?];
        }
    };
    ($name:ident { $($found:ident)* }
        $(#[$of:meta])* $seen:vis $field:ident: $kind:ty as $reader:literal, $($rest:tt)*) => {
        $crate::from_json_names! { $name { $($found)* $field } $($rest)* }
    };
    ($name:ident { $($found:ident)* }
        $(#[$of:meta])* $seen:vis $field:ident: $kind:ty, $($rest:tt)*) => {
        $crate::from_json_names! { $name { $($found)* $field } $($rest)* }
    };
}

/// The structs of `from_json` that derive `Serialize` too.
#[macro_export]
macro_rules! to_json {
    ($($name:ident),*) => {$(
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
                $name::serialize(self, to)
            }
        }
    )*};
}
pub use to_json;

/// Go's own limit.
const MAX_DEPTH: usize = 10_000;
/// What any thread's stack has room for.
const SHALLOW: usize = 128;
/// Reading, redacting, writing and dropping MAX_DEPTH levels takes between 16 and 24 MB in a debug build.
const STACK: usize = 128 << 20;

/// What comes of a text's JSON value. None when the text is no JSON or Go refuses it. Deep values recurse on a stack of
/// their own, because one that a thread has no room for ends the process. The caller waits for the thread of that stack.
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
    #[expect(
        clippy::disallowed_methods,
        reason = "spawns a dedicated thread with a larger stack for deep JSON"
    )]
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
