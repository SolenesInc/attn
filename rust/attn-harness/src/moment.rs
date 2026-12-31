//! A moment as Go writes it, whose zero time stands for none.

use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serializer};

pub type Moment = Option<std::time::SystemTime>;

pub fn serialize<S: Serializer>(at: &Moment, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&rfc3339_nano(at.unwrap_or_else(zero_time)))
}

pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Moment, D::Error> {
    let Some(text) = Option::<String>::deserialize(from)? else {
        return Ok(None);
    };
    let at = parse_rfc3339(&text);
    let at = at.ok_or_else(|| D::Error::custom(format!("{text:?} is no time")))?;
    Ok(Some(at).filter(|at| *at != zero_time()))
}

pub mod required {
    use std::time::SystemTime;

    use attn_rt::golang::{parse_rfc3339, rfc3339_nano};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(at: &SystemTime, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&rfc3339_nano(*at))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
        let text = String::deserialize(from)?;
        parse_rfc3339(&text).ok_or_else(|| D::Error::custom(format!("{text:?} is no time")))
    }
}
