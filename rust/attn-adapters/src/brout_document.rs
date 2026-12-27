//! Brout's document and its secrets, which are kept apart.

use std::collections::BTreeMap;

#[cfg(test)]
use attn_rt::golang;
use attn_rt::golang::quote;
use brout::gateway::{Config, Secret};
use brout::golang::json;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSecrets {
    #[serde(skip_serializing_if = "String::is_empty")]
    api_key: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<String, String>,
}

pub type Secrets = BTreeMap<String, ProviderSecrets>;

pub fn parse_document(text: &str) -> Result<Config, String> {
    match text.trim().is_empty() {
        true => Ok(Config::default()),
        false => Config::from_json(text.as_bytes()),
    }
}

pub fn fill(mut doc: Config, secrets: &Secrets) -> Config {
    for (name, provider) in &mut doc.providers {
        let Some(held) = secrets.get(name) else {
            continue;
        };
        if provider.api_key.is_kept() && !held.api_key.is_empty() {
            provider.api_key = Secret::set(&held.api_key);
        }
        for (header, value) in &mut provider.headers {
            let held = held.headers.get(header).filter(|held| !held.is_empty());
            if let Some(held) = held.filter(|_| value.is_kept()) {
                *value = Secret::set(held);
            }
        }
    }
    doc
}

/// The document with the mark true in place of each secret, and the secrets. A secret shows its value only in JSON.
pub fn split(mut doc: Config) -> (Config, Secrets) {
    let encoded: Value = serde_json::from_slice(&json::marshal(&doc)).unwrap_or_default();
    let mut secrets = Secrets::new();
    for (name, provider) in &mut doc.providers {
        let values = &encoded["providers"][name];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let mut held = ProviderSecrets {
            api_key: text(&values["api_key"]),
            headers: BTreeMap::new(),
        };
        if !provider.api_key.is_none() {
            provider.api_key = Secret::KEPT;
        }
        for (header, value) in &mut provider.headers {
            let shown = text(&values["headers"][header]);
            if !shown.is_empty() {
                held.headers.insert(header.clone(), shown);
            }
            if !value.is_none() {
                *value = Secret::KEPT;
            }
        }
        if !held.api_key.is_empty() || !held.headers.is_empty() {
            secrets.insert(name.clone(), held);
        }
    }
    (doc, secrets)
}

/// Reads the first value as Go's decoder does when it allows no unknown field. Brout's own reader skips one.
pub fn decode_strictly(document: &[u8]) -> Result<Config, String> {
    let (value, _) = json::decode(document).map_err(json::Syntax::decoder)?;
    let Some(unknown) = first_unknown(value) else {
        return Config::from_json(value.raw());
    };
    // Go says what is wrong first. So whatever stands before the unknown field is read on its own.
    let start = value.raw().as_ptr() as usize;
    let read = unknown.value.as_ptr() as usize - start + unknown.value.len();
    let mut before = value.raw()[..read].to_vec();
    before.extend(std::iter::repeat_n(b'}', unknown.depth));
    Config::from_json(&before)?;
    Err(format!("json: unknown field {}", quote(&unknown.key)))
}

struct Unknown<'a> {
    key: String,
    value: &'a [u8],
    /// How many objects are open around it.
    depth: usize,
}

fn first_unknown(document: json::Value<'_>) -> Option<Unknown<'_>> {
    const DOCUMENT: [&str; 3] = ["routing", "attempt_timeout", "providers"];
    const PROVIDER: [&str; 6] = [
        "protocol",
        "base_url",
        "api_key",
        "api_key_env",
        "headers",
        "headers_env",
    ];
    let is_object = |value: json::Value<'_>| matches!(value.kind(), json::Kind::Object);
    let knows = |fields: &[&str], key: &str| fields.iter().any(|field| json::names(key, field));
    if !is_object(document) {
        return None;
    }
    for (key, value) in document.members() {
        if !knows(&DOCUMENT, &key) {
            let value = value.raw();
            return Some(Unknown {
                key,
                value,
                depth: 1,
            });
        }
        if !json::names(&key, "providers") || !is_object(value) {
            continue;
        }
        for (_, provider) in value.members().filter(|(_, provider)| is_object(*provider)) {
            let unknown = provider.members().find(|(key, _)| !knows(&PROVIDER, key));
            if let Some((key, value)) = unknown {
                let value = value.raw();
                return Some(Unknown {
                    key,
                    value,
                    depth: 3,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_document_says_what_go_says_first() {
        let cases = [
            (r#"{"routing": ["a/b"]} trailing"#, Ok(1)),
            (
                r#"{"extra": 1, "routing": 2}"#,
                Err(r#"json: unknown field "extra""#),
            ),
            (
                r#"{"routing": 2, "extra": 1}"#,
                Err(
                    "json: cannot unmarshal number into Go struct field Config.routing of type []string",
                ),
            ),
            (
                r#"{"providers": {"x": {"api_key": "k", "nope": {"a": [1]}}}}"#,
                Err(r#"json: unknown field "nope""#),
            ),
            ("", Err("EOF")),
            ("{", Err("unexpected EOF")),
        ];
        for (document, expected) in cases {
            let read = decode_strictly(document.as_bytes()).map(|doc| doc.routing.len());
            assert_eq!(read, expected.map_err(String::from), "{document}");
        }
    }

    #[test]
    fn secrets_leave_the_document_and_come_back() {
        let text = r#"{"providers":{"p":{"protocol":"openai","api_key":"k-1","headers":{"X-A":"v","X-B":""}},"q":{}}}"#;
        let (kept, secrets) = split(parse_document(text).unwrap());
        let kept = String::from_utf8(json::marshal(&kept)).unwrap();
        assert!(!kept.contains("k-1"), "{kept}");
        let stored = golang::json(&secrets).unwrap();
        assert_eq!(stored, r#"{"p":{"api_key":"k-1","headers":{"X-A":"v"}}}"#);
        let secrets: Secrets = serde_json::from_str(&stored).unwrap();
        let (_, again) = split(fill(parse_document(&kept).unwrap(), &secrets));
        assert_eq!(golang::json(&again).unwrap(), stored);
    }
}
