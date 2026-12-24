use attn_rt::golang::filepath;

use crate::config;

pub const ENV_VAR: &str = "ATTN_TOOL_HOME";
pub const SCRATCH_ENV_VAR: &str = "ATTN_SCRATCH_TOOL_HOME";

pub fn dir() -> Result<String, String> {
    let named = config::trimmed_env(ENV_VAR);
    if !named.is_empty() {
        return Ok(filepath::clean(&named));
    }
    if scratch() {
        return Ok(filepath::join(&[&config::data_dir(), "tool-home"]));
    }
    assert!(
        !config::under_test(),
        "toolhome: ATTN_TOOL_HOME is not set under cargo test: a test must never resolve the real HOME through the paths of a tool (~/.claude, ~/.codex, ~/.agents). Set ATTN_TOOL_HOME to a folder of the test's own"
    );
    config::user_home_dir().ok_or_else(|| "$HOME is not defined".into())
}

pub fn scratch() -> bool {
    config::env(SCRATCH_ENV_VAR) == "1"
}
