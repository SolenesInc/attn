//! JSON that a caller wrote by hand, read as Go's decoder reads it when it refuses the fields it does not know.

use attn_documents::attndoc::json::Value;
use attn_rt::golang::quote;

pub type Read<T> = Result<T, String>;

fn wrong(key: &str, wanted: &str) -> String {
    format!("{} must be {wanted}", quote(key))
}

pub fn text(key: &str, value: &Value) -> Read<String> {
    match value {
        Value::Null => Ok(String::new()),
        value => value
            .as_str()
            .map(String::from)
            .ok_or_else(|| wrong(key, "a string")),
    }
}

pub fn number(key: &str, value: &Value) -> Read<i64> {
    match value {
        Value::Null => Ok(0),
        value => value.as_i64().ok_or_else(|| wrong(key, "a whole number")),
    }
}

pub fn flag(key: &str, value: &Value) -> Read<bool> {
    match value {
        Value::Null => Ok(false),
        Value::Bool(flag) => Ok(*flag),
        _ => Err(wrong(key, "true or false")),
    }
}

pub fn list<T>(key: &str, value: &Value, item: impl Fn(&Value) -> Read<T>) -> Read<Vec<T>> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => items.iter().map(item).collect(),
        _ => Err(wrong(key, "an array")),
    }
}

/// Hands over each field, its name in small letters. One that `field` answers with false is unknown.
pub fn fields(
    what: &str,
    value: &Value,
    mut field: impl FnMut(&str, &Value) -> Read<bool>,
) -> Read<()> {
    let object = match value {
        Value::Null => return Ok(()),
        Value::Object(object) => object,
        _ => return Err(format!("{what} must be an object")),
    };
    for (key, value) in object.iter() {
        if !field(&key.to_lowercase(), value)? {
            return Err(format!("json: unknown field {}", quote(key)));
        }
    }
    Ok(())
}
