pub use attn_protocol::go_values::SESSION_SHORT_ID_PREFIX as PREFIX;
pub use attn_protocol::session_id::{key_of, names, short};

/// What the ids that a reference means start with.
pub fn id_prefix(reference: &str) -> String {
    match key_of(reference) {
        Some(key) if reference.starts_with(PREFIX) => format!("{:08x}", key << 2)[..7].to_string(),
        _ => reference.to_string(),
    }
}
