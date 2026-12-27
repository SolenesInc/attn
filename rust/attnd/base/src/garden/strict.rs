use attn_documents::attndoc::json::Value;
use attn_rt::golang::quote;

pub type Read<T> = Result<T, String>;

pub fn wrong(key: &str, wanted: &str) -> String {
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
