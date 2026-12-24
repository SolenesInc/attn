//! Go's named strings: a value with a name on the wire and in the files that attn keeps.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serializer};

pub trait Named: Copy + 'static {
    const ALL: &'static [Self];

    fn as_str(self) -> &'static str;

    /// None for a name that attn does not know.
    fn read(name: &str) -> Option<Self> {
        let mut all = Self::ALL.iter().copied();
        all.find(|known| known.as_str() == name)
    }
}

macro_rules! names {
    ($($(#[$meta:meta])* pub enum $type:ident { $($(#[$doc:meta])* $variant:ident = $name:literal,)* })*) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $type {
            $($(#[$doc])* $variant,)*
        }

        impl $crate::names::Named for $type {
            const ALL: &'static [$type] = &[$($type::$variant,)*];

            fn as_str(self) -> &'static str {
                match self {
                    $($type::$variant => $name,)*
                }
            }
        }

        impl std::fmt::Display for $type {
            fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str($crate::names::Named::as_str(*self))
            }
        }

        impl serde::Serialize for $type {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.serialize_str($crate::names::Named::as_str(*self))
            }
        }
    )*};
}
pub(crate) use names;

/// Go's empty string for a name that is not set.
pub fn or_empty<T: Named, S: Serializer>(name: &Option<T>, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(name.map_or("", Named::as_str))
}

pub fn known<'de, T: Named, D: Deserializer<'de>>(from: D) -> Result<Option<T>, D::Error> {
    let name = Option::<Cow<str>>::deserialize(from)?;
    Ok(name.and_then(|name| T::read(&name)))
}

/// Names that a file keeps. One that attn does not know is kept as it is, so an older attn reads what a newer one wrote.
macro_rules! stored_names {
    ($($(#[$meta:meta])* pub struct $type:ident { $($(#[$doc:meta])* $variant:ident = $name:literal,)* })*) => {$(
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(transparent)]
        pub struct $type(std::borrow::Cow<'static, str>);

        impl $type {
            $($(#[$doc])* pub const $variant: $type = $type(std::borrow::Cow::Borrowed($name));)*

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }
        }

        impl From<String> for $type {
            fn from(name: String) -> $type {
                $type(name.into())
            }
        }

        impl std::fmt::Display for $type {
            fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str(&self.0)
            }
        }
    )*};
}
pub(crate) use stored_names;
