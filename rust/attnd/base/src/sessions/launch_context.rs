use attn_foundation::setting;
use attn_transcript::prompts::{Launch, hint_settings};

pub struct LaunchContext {
    pub launch: Launch,
    pub awareness_dirs: Vec<String>,
    pub version: i64,
}

/// Whether what the agents are told changes with the setting.
pub fn is_instruction_setting(key: &str) -> bool {
    let settings = [
        &setting::GARDEN_V2_ENABLED,
        &setting::ASKS_ENABLED,
        &setting::ANALYTICS_ENABLED,
        &setting::ANALYTICS_TOOL_VENTS,
        &setting::NOTEBOOK_ROOT,
        &setting::BOT_CHAT_SHOWS,
    ];
    settings.iter().any(|setting| setting.key == key) || hint_settings().contains(&key)
}
