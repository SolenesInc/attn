use attn_rt::golang::compact_json;
use serde::ser::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

/// Go's json.RawMessage: JSON kept as it was written, empty when there is none. A null is JSON too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawJson(String);

impl RawJson {
    /// The text is JSON, or empty.
    pub fn new(text: impl Into<String>) -> RawJson {
        RawJson(text.into())
    }

    pub fn text(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for RawJson {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        if self.is_empty() {
            return to.serialize_unit();
        }
        let raw = RawValue::from_string(compact_json(&self.0)).map_err(S::Error::custom)?;
        raw.serialize(to)
    }
}

impl<'de> Deserialize<'de> for RawJson {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<RawJson, D::Error> {
        let raw = Box::<RawValue>::deserialize(from)?;
        Ok(RawJson(raw.get().into()))
    }
}
