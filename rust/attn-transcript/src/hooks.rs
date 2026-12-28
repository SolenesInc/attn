mod subagents;

use std::collections::BTreeMap;

use attn_rt::golang;
use serde::Serialize;

pub use crate::prompts::{Launch, LaunchBot};
use crate::{gojson, prompts};
pub use subagents::for_subagents;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HookEntry {
    pub matcher: String,
    pub hooks: Vec<Hook>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Hook {
    #[serde(rename = "type")]
    pub kind: String,
    pub command: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub args: Vec<String>,
}

pub type Hooks = BTreeMap<String, Vec<HookEntry>>;

#[derive(Serialize)]
struct SettingsConfig<'a> {
    hooks: Hooks,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    env: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permissions: Option<Permissions<'a>>,
}

#[derive(Serialize)]
struct Permissions<'a> {
    allow: &'a [String],
}

pub fn garden_guidance() -> String {
    prompts::render_text("session", "garden-guidance", &[])
}

/// Claude Code's settings for one session: the hooks that report to attn, the environment and the allowed tools.
pub fn generate(
    session_id: &str,
    socket_path: &str,
    wrapper_path: &str,
    launch_map: &str,
    env: &BTreeMap<String, String>,
    allow: &[String],
) -> String {
    let wrapper = match wrapper_path.trim() {
        "" => "attn",
        wrapper => wrapper,
    };
    let attn = format!(
        "ATTN_SOCKET_PATH={} {}",
        shell_quote(socket_path.trim()),
        shell_quote(wrapper)
    );
    let started = "startup|resume|clear|compact|fork";
    let working = r#" "working" "user_prompt_submit""#;
    let pending = r#" "pending_approval""#;
    let reports = [
        ("SessionStart", started, "_hook-session-start", ""),
        ("UserPromptSubmit", "*", "_hook-state", working),
        ("Notification", "*", "_hook-notification", ""),
        ("StopFailure", "*", "_hook-stop-failure", ""),
        ("PreCompact", "*", "_hook-compact", " start"),
        ("PostCompact", "*", "_hook-compact", " end"),
        ("PostModelSwitch", "*", "_hook-model-switch", ""),
        ("PermissionRequest", "*", "_hook-state", pending),
        ("PostToolUse", "*", "_hook-tool-use", ""),
    ];
    let mut hooks = for_subagents(launch_map);
    hooks.extend(reports.map(|(event, matcher, report, with)| {
        let hook = Hook {
            kind: "command".into(),
            command: format!(r#"{attn} {report} "{session_id}"{with}"#),
            args: Vec::new(),
        };
        let entry = HookEntry {
            matcher: matcher.into(),
            hooks: vec![hook],
        };
        (event.to_string(), vec![entry])
    }));
    let config = SettingsConfig {
        hooks,
        env,
        permissions: (!allow.is_empty()).then_some(Permissions { allow }),
    };
    golang::json_indent(&config).unwrap_or_default()
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}
