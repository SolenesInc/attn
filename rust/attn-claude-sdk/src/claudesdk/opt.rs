use std::fmt;
use std::marker::PhantomData;

use attn_rt::golang;
use serde::de::{DeserializeOwned, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

pub type Raw = Box<RawValue>;

pub fn raw(text: impl Into<String>) -> Option<Raw> {
    RawValue::from_string(text.into()).ok()
}

pub fn null_raw() -> Raw {
    to_raw(&())
}

pub fn to_raw(value: &(impl Serialize + ?Sized)) -> Raw {
    raw(marshal(value)).unwrap_or_else(|| RawValue::NULL.to_owned())
}

/// Go's json.Marshal: compact, with what HTML reads as markup escaped, in raw values too.
pub fn marshal(value: &(impl Serialize + ?Sized)) -> String {
    match serde_json::to_string(value) {
        Ok(text) => golang::compact_json(&text),
        Err(_) => "null".to_string(),
    }
}

/// Mends what Go's decoder mends and serde refuses, only when serde refuses, so a member kept raw stays as written.
pub fn parse<T: DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
    serde_json::from_str(text)
        .or_else(|_| serde_json::from_str(&golang::tolerant_json(text.as_bytes())))
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A null reads as the zero value, as Go reads it.
pub(crate) fn zero<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A field that is there is set, a null too, as Go's Opt reads it.
pub(crate) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Ok(Some(Option::<T>::deserialize(d)?.unwrap_or_default()))
}

pub(crate) fn present_raw<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Raw>, D::Error> {
    Raw::deserialize(d).map(Some)
}

pub(crate) fn zero_list<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    let list = Option::<Vec<Option<T>>>::deserialize(d)?.unwrap_or_default();
    Ok(list.into_iter().map(Option::unwrap_or_default).collect())
}

pub(crate) fn nullable_list<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<Null<Vec<T>>, D::Error> {
    Ok(
        Option::<Vec<Option<T>>>::deserialize(d)?.map_or(Null::Null, |list| {
            Null::Some(list.into_iter().map(Option::unwrap_or_default).collect())
        }),
    )
}

pub(crate) fn lenient_list<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    let list: Vec<Raw> = lenient(d)?;
    Ok(list
        .iter()
        .map(|value| parse(value.get()).unwrap_or_default())
        .collect())
}

/// Set by any value that is there, the zero value for one of another type.
pub(crate) fn present_lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<Option<T>, D::Error> {
    lenient(d).map(Some)
}

pub(crate) fn present_record<'de, D: Deserializer<'de>, V: Deserialize<'de>>(
    d: D,
) -> Result<Option<Record<V>>, D::Error> {
    Record::deserialize(d).map(Some)
}

/// An options object. serde also reads a struct from an array, which Go refuses.
pub(crate) fn parse_object<T: DeserializeOwned + Default>(text: &str) -> Result<T, String> {
    if text.trim_start().starts_with('[') {
        return Err("json: cannot unmarshal array into an options object".to_string());
    }
    parse::<Option<T>>(text)
        .map(Option::unwrap_or_default)
        .map_err(|e| e.to_string())
}

/// A field of another type keeps the zero value and the rest of the struct is still read, as json.Unmarshal does.
pub(crate) fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    let value = Raw::deserialize(d)?;
    Ok(parse(value.get()).unwrap_or_default())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, PartialOrd, Deserialize)]
#[serde(transparent)]
pub struct Float(pub f64);

impl Serialize for Float {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if !self.0.is_finite() {
            return Err(serde::ser::Error::custom("unsupported value"));
        }
        // Go's encoding/json keeps the sign of a zero, which JSON.stringify drops.
        let text = if self.0 == 0.0 && self.0.is_sign_negative() {
            "-0".to_string()
        } else {
            super::stringify::js_number(self.0)
        };
        match raw(text) {
            Some(number) => number.serialize(s),
            None => s.serialize_f64(self.0),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Null<T> {
    #[default]
    Absent,
    Null,
    Some(T),
}

impl<T> Null<T> {
    pub fn get(&self) -> Option<&T> {
        match self {
            Null::Some(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Null::Null)
    }

    pub fn is_absent(&self) -> bool {
        matches!(self, Null::Absent)
    }
}

impl<T: Serialize> Serialize for Null<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Null::Some(value) => value.serialize(s),
            _ => s.serialize_none(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Null<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Option::<T>::deserialize(d)?.map_or(Null::Null, Null::Some))
    }
}

/// A TypeScript Record: a JSON object whose keys keep their order.
#[derive(Debug, Clone, PartialEq)]
pub struct Record<V>(pub Vec<(String, V)>);

impl<V> Default for Record<V> {
    fn default() -> Self {
        Record(Vec::new())
    }
}

impl<V> Record<V> {
    pub fn new() -> Self {
        Record::default()
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn push(&mut self, key: impl Into<String>, value: V) {
        self.0.push((key.into(), value));
    }

    pub fn set(&mut self, key: &str, value: V) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => *old = value,
            None => self.push(key, value),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
}

impl<V: Serialize> Serialize for Record<V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Record<V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Entries<V>(PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for Entries<V> {
            type Value = Record<V>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a record is a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Record<V>, A::Error> {
                let mut record = Record::new();
                while let Some(entry) = map.next_entry::<String, V>()? {
                    record.0.push(entry);
                }
                Ok(record)
            }
        }
        d.deserialize_map(Entries(PhantomData))
    }
}

/// An object read one field at a time, so one field of another type leaves the others readable.
pub(crate) struct Obj(Record<Raw>);

impl Obj {
    /// None when the text is neither an object nor null, which json.Unmarshal refuses for a struct.
    pub(crate) fn read(text: &str) -> Option<Obj> {
        parse::<Option<Record<Raw>>>(text)
            .ok()
            .map(|fields| Obj(fields.unwrap_or_default()))
    }

    pub(crate) fn lossy(text: &str) -> Obj {
        Obj::read(text).unwrap_or(Obj(Record::new()))
    }

    pub(crate) fn raw(&self, key: &str) -> Option<&Raw> {
        self.0
            .0
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub(crate) fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.raw(key)
            .and_then(|v| parse::<Option<T>>(v.get()).ok())
            .flatten()
    }

    pub(crate) fn text(&self, key: &str) -> String {
        self.get(key).unwrap_or_default()
    }

    pub(crate) fn flag(&self, key: &str) -> bool {
        self.get(key).unwrap_or_default()
    }

    /// None when the field holds another type, which fails the whole json.Unmarshal in Go.
    pub(crate) fn checked<T: DeserializeOwned + Default>(&self, key: &str) -> Option<T> {
        match self.raw(key) {
            None => Some(T::default()),
            Some(v) => parse::<Option<T>>(v.get())
                .ok()
                .map(Option::unwrap_or_default),
        }
    }
}
