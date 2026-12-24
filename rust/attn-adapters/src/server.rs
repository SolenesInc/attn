use attn_harness::harness::TerminalID;
use sha2::{Digest, Sha256};

pub fn profile_key(profile: &str) -> String {
    let sum = Sha256::digest(profile.as_bytes());
    sum[..4].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn terminal_id(prefix: &str, profile: &str) -> TerminalID {
    format!("{prefix}{}", profile_key(profile))
}
