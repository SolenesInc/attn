//! Go's json.Unmarshal of an answer: null, like a field that is not there, leaves the zero value.

use attn_rt::golang::tolerant_json;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::Result;
use crate::error::Error;

pub fn parse<T: DeserializeOwned + Default>(body: &[u8]) -> Result<T> {
    let read = || {
        let value = without_nulls(serde_json::from_str(&tolerant_json(body))?);
        serde_json::from_value::<Option<T>>(value)
    };
    let answer = read().map_err(|err| Error::new(err.to_string()))?;
    Ok(answer.unwrap_or_default())
}

fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let said = fields.into_iter().filter(|(_, value)| !value.is_null());
            Value::Object(
                said.map(|(key, value)| (key, without_nulls(value)))
                    .collect(),
            )
        }
        Value::Array(items) => {
            let item = |item| match item {
                Value::Null => Value::Object(Map::new()),
                item => without_nulls(item),
            };
            items.into_iter().map(item).collect()
        }
        other => other,
    }
}
