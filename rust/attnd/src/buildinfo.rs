const fn or(value: Option<&'static str>, fallback: &'static str) -> &'static str {
    match value {
        Some(value) => value,
        None => fallback,
    }
}

pub const VERSION: &str = or(option_env!("ATTN_VERSION"), "dev");
pub const SOURCE_FINGERPRINT: &str = or(option_env!("ATTN_SOURCE_FINGERPRINT"), "unknown");
pub const SNAPSHOT_FORMAT: &str = or(option_env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT"), "unknown");
