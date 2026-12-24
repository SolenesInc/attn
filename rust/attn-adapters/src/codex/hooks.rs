use attn_harness::harness::APPROVED_AGENT_TOOLS;
use serde_json::Value;

/// One setting of Codex, by its dotted key.
pub struct CodexSetting {
    pub key: String,
    pub value: Value,
}

impl CodexSetting {
    pub fn new(key: impl Into<String>, value: impl Into<Value>) -> CodexSetting {
        CodexSetting {
            key: key.into(),
            value: value.into(),
        }
    }
}

pub fn codex_agent_tool_server(url: &str, auth: CodexSetting) -> Vec<CodexSetting> {
    const KEY: &str = "mcp_servers.attn.";
    let mut settings = vec![
        CodexSetting::new(format!("{KEY}url"), url),
        CodexSetting::new(format!("{KEY}{}", auth.key), auth.value),
    ];
    settings.extend(
        APPROVED_AGENT_TOOLS
            .map(|tool| CodexSetting::new(format!("{KEY}tools.{tool}.approval_mode"), "approve")),
    );
    settings
}
