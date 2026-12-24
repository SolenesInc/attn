use std::time::SystemTime;

use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A moment as the document holds it. Go writes it in the machine's time zone, and what was read is written back as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Time {
    at: SystemTime,
    text: String,
}

impl Time {
    pub fn at(&self) -> SystemTime {
        self.at
    }
}

impl From<SystemTime> for Time {
    fn from(at: SystemTime) -> Self {
        Self {
            at,
            text: rfc3339_nano(at),
        }
    }
}

impl Default for Time {
    fn default() -> Self {
        zero_time().into()
    }
}

impl Serialize for Time {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.text.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Some(text) = Option::<String>::deserialize(deserializer)? else {
            return Ok(Self::default());
        };
        let at = parse_rfc3339(&text)
            .ok_or_else(|| D::Error::custom(format_args!("{text:?} is not a time of RFC 3339")))?;
        Ok(Self { at, text })
    }
}
