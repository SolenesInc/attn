use attn_rt::golang::decode_base64;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A page of a chat's rows, deflated.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatRows {
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub page: Vec<u8>,
}

fn to_base64<S: Serializer>(page: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&STANDARD.encode(page))
}

fn from_base64<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    decode_base64(&String::deserialize(from)?).map_err(D::Error::custom)
}
