use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
#[cfg(feature = "missing_as_zero")]
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

/// A struct read from a JSON object over its default value. It does what `derive(Deserialize)` does for JSON in about
/// 20 lines of code instead of 435, for 1,281 structs (2026-12-27).
pub(crate) trait Object<'de>: Default {
    const NAME: &'static str;
    /// Sorted.
    const FIELDS: &'static [&'static str];
    /// The places in `FIELDS` of those that an object must have.
    #[cfg(not(feature = "missing_as_zero"))]
    const REQUIRED: &'static [usize];

    fn read<A: MapAccess<'de>>(&mut self, field: usize, from: &mut A) -> Result<(), A::Error>;
}

pub(crate) fn object<'de, T: Object<'de>, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    from.deserialize_struct(T::NAME, T::FIELDS, ObjectOf(PhantomData))
}

macro_rules! read_object {
    ($name:ident requires [$($required:literal),*] reads [$($place:literal $key:literal $field:ident $reader:ident),*]) => {
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                $crate::object::object(from)
            }
        }

        impl<'de> $crate::object::Object<'de> for $name {
            const NAME: &'static str = stringify!($name);
            const FIELDS: &'static [&'static str] = &[$($key),*];
            #[cfg(not(feature = "missing_as_zero"))]
            const REQUIRED: &'static [usize] = &[$($required),*];

            fn read<A: serde::de::MapAccess<'de>>(&mut self, field: usize, from: &mut A) -> Result<(), A::Error> {
                match field {
                    $($place => $crate::object::$reader(&mut self.$field, from),)*
                    _ => from.next_value::<serde::de::IgnoredAny>().map(drop),
                }
            }
        }
    };
}
pub(crate) use read_object;

struct ObjectOf<T>(PhantomData<T>);

impl<'de, T: Object<'de>> Visitor<'de> for ObjectOf<T> {
    type Value = T;

    fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "struct {}", T::NAME)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<T, A::Error> {
        let mut object = T::default();
        let mut seen = Seen::default();
        let mut next = 0;
        while let Some(field) = from.next_key_seed(PlaceIn {
            names: T::FIELDS,
            likely: next,
        })? {
            next = field + 1;
            if let Some(name) = T::FIELDS.get(field)
                && !seen.add(field)
            {
                return Err(A::Error::duplicate_field(name));
            }
            object.read(field, &mut from)?;
        }
        #[cfg(not(feature = "missing_as_zero"))]
        if let Some(missing) = T::REQUIRED.iter().find(|field| !seen.has(**field)) {
            return Err(A::Error::missing_field(T::FIELDS[*missing]));
        }
        Ok(object)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, from: A) -> Result<T, A::Error> {
        let mut object = T::default();
        let mut from = InOrder { from, ended: false };
        for field in 0..T::FIELDS.len() {
            match object.read(field, &mut from) {
                Err(_) if from.ended => return ended_at(field, object),
                read => read?,
            }
        }
        Ok(object)
    }
}

/// A list in the place of an object: the values of the fields in their order. A list that ends early leaves the rest out.
struct InOrder<A> {
    from: A,
    ended: bool,
}

impl<'de, A: SeqAccess<'de>> MapAccess<'de> for InOrder<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        _: K,
    ) -> Result<Option<K::Value>, A::Error> {
        Ok(None)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        let value = self.from.next_element_seed(seed)?;
        self.ended = value.is_none();
        value.ok_or_else(|| A::Error::custom("the list ended"))
    }
}

#[cfg(feature = "missing_as_zero")]
#[allow(clippy::unnecessary_wraps)]
fn ended_at<'de, T: Object<'de>, E: Error>(_: usize, object: T) -> Result<T, E> {
    Ok(object)
}

#[cfg(not(feature = "missing_as_zero"))]
fn ended_at<'de, T: Object<'de>, E: Error>(field: usize, object: T) -> Result<T, E> {
    let Some(missing) = T::REQUIRED.iter().find(|required| **required >= field) else {
        return Ok(object);
    };
    let count = T::FIELDS.len();
    let elements = if count == 1 { "element" } else { "elements" };
    let whole = format!("struct {} with {count} {elements}", T::NAME);
    Err(E::invalid_length(*missing, &whole.as_str()))
}

/// The most fields of a struct is 74 (2026-12-27).
#[derive(Default)]
struct Seen([u128; 4]);

impl Seen {
    fn has(&self, field: usize) -> bool {
        self.0[field / 128] & (1 << (field % 128)) != 0
    }

    fn add(&mut self, field: usize) -> bool {
        let new = !self.has(field);
        self.0[field / 128] |= 1 << (field % 128);
        new
    }
}

/// The place of a name among these, or past the last for one that is not there. Messages are written in the order of
/// the names, so the place after the last one read is looked at first: 4.6 instead of 6.7 us for a session (2026-12-27).
struct PlaceIn {
    names: &'static [&'static str],
    likely: usize,
}

impl<'de> DeserializeSeed<'de> for PlaceIn {
    type Value = usize;

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<usize, D::Error> {
        from.deserialize_identifier(self)
    }
}

impl Visitor<'_> for PlaceIn {
    type Value = usize;

    fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("field identifier")
    }

    fn visit_str<E: Error>(self, name: &str) -> Result<usize, E> {
        if self.names.get(self.likely) == Some(&name) {
            return Ok(self.likely);
        }
        Ok(self.names.binary_search(&name).unwrap_or(self.names.len()))
    }
}

pub(crate) fn plain<'de, T: Deserialize<'de>, A: MapAccess<'de>>(
    into: &mut T,
    from: &mut A,
) -> Result<(), A::Error> {
    *into = from.next_value()?;
    Ok(())
}

pub(crate) fn null_as_default<'de, T: Default + Deserialize<'de>, A: MapAccess<'de>>(
    into: &mut T,
    from: &mut A,
) -> Result<(), A::Error> {
    *into = from.next_value::<Option<T>>()?.unwrap_or_default();
    Ok(())
}

#[cfg(not(feature = "missing_as_zero"))]
pub(crate) use {null_as_default as many, plain as many_or_none, plain as required};

#[cfg(feature = "missing_as_zero")]
pub(crate) use {many as many_or_none, null_as_default as required};

#[cfg(feature = "missing_as_zero")]
pub(crate) fn many<'de, M: Many<'de>, A: MapAccess<'de>>(
    into: &mut M,
    from: &mut A,
) -> Result<(), A::Error> {
    *into = from.next_value::<Read<M>>()?.0;
    Ok(())
}

#[cfg(feature = "missing_as_zero")]
struct OrZero<T>(T);

#[cfg(feature = "missing_as_zero")]
impl<'de, T: Default + Deserialize<'de>> Deserialize<'de> for OrZero<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(OrZero(Option::<T>::deserialize(from)?.unwrap_or_default()))
    }
}

/// Many values as Go reads them: null holds none, and a null among them is a zero value.
#[cfg(feature = "missing_as_zero")]
pub(crate) trait Many<'de>: Sized {
    fn read<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error>;
}

#[cfg(feature = "missing_as_zero")]
struct Read<M>(M);

#[cfg(feature = "missing_as_zero")]
impl<'de, M: Many<'de>> Deserialize<'de> for Read<M> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        M::read(from).map(Read)
    }
}

#[cfg(feature = "missing_as_zero")]
impl<'de, T: Default + Deserialize<'de>> Many<'de> for Vec<T> {
    fn read<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let OrZero(read) = OrZero::<Vec<OrZero<T>>>::deserialize(from)?;
        Ok(read.into_iter().map(|value| value.0).collect())
    }
}

#[cfg(feature = "missing_as_zero")]
impl<'de, T: Default + Deserialize<'de>> Many<'de> for BTreeMap<String, T> {
    fn read<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let OrZero(read) = OrZero::<BTreeMap<String, OrZero<T>>>::deserialize(from)?;
        Ok(read
            .into_iter()
            .map(|(key, value)| (key, value.0))
            .collect())
    }
}

#[cfg(feature = "missing_as_zero")]
impl<'de, M: Many<'de>> Many<'de> for Option<M> {
    fn read<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(Option::<Read<M>>::deserialize(from)?.map(|read| read.0))
    }
}
