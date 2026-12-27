use std::collections::BTreeMap;

use attn_protocol::go_values::SETTINGS;

/// Whether the daemon's boolean setting `key` is on: its stored value when there is one, else
/// its default.
pub fn on(settings: &BTreeMap<String, String>, key: &str) -> bool {
    match settings.get(key).map(String::as_str) {
        Some(value) if !value.is_empty() => value == "true",
        _ => default_of(key) == "true",
    }
}

/// The default the daemon gives setting `key`; empty when it has none.
pub fn default_of(key: &str) -> &'static str {
    (SETTINGS.iter().find(|s| s.key == key)).map_or("", |s| s.default)
}
