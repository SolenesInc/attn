use std::fmt::Write;

use attn_harness::harness::{
    APPROVED_AGENT_TOOLS, McpServer, bearer_env_ref, expand_env_template, has_env_ref,
    single_env_ref,
};
use attn_rt::golang::text::equal_fold;
use attn_rt::golang::{self, quote};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::caller::SHARED_PROFILE_ENV;

/// One setting of Codex, by its dotted key.
#[derive(Clone, Debug, PartialEq)]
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

    /// The setting as Codex's `-c` takes it.
    pub fn override_text(&self) -> String {
        let value = golang::json(&self.value).unwrap_or_default();
        format!("{}={value}", self.key)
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

pub fn codex_plugin_mcp_servers(
    servers: &[McpServer],
    lookup: &dyn Fn(&str) -> String,
) -> Vec<CodexSetting> {
    let mut settings = Vec::new();
    for server in servers {
        if server.name.is_empty() || equal_fold(&server.name, "attn") {
            continue;
        }
        let mut set = |key: &str, value: Value| {
            let key = format!("mcp_servers.{}.{key}", server.name);
            settings.push(CodexSetting::new(key, value));
        };
        if !server.url.is_empty() {
            set("url", server.url.clone().into());
            for (header, raw) in &server.headers {
                if let Some(variable) = bearer_env_ref(header, raw) {
                    set("bearer_token_env_var", variable.into());
                    continue;
                }
                let segment = key_segment(header);
                match single_env_ref(raw) {
                    Some(variable) => {
                        set(&format!("env_http_headers.{segment}"), variable.into());
                    }
                    None => set(
                        &format!("http_headers.{segment}"),
                        expanded(raw, lookup).into(),
                    ),
                }
            }
            continue;
        }
        if server.command.is_empty() {
            continue;
        }
        set("command", server.command.clone().into());
        if !server.args.is_empty() {
            set("args", server.args.clone().into());
        }
        let mut passed = Vec::new();
        for (name, raw) in &server.env {
            match single_env_ref(raw) {
                Some(variable) if variable == name => passed.push(name.clone()),
                _ => set(&format!("env.{name}"), expanded(raw, lookup).into()),
            }
        }
        if !passed.is_empty() {
            set("env_vars", passed.into());
        }
    }
    settings
}

fn expanded(raw: &str, lookup: &dyn Fn(&str) -> String) -> String {
    match has_env_ref(raw) {
        true => expand_env_template(raw, lookup),
        false => raw.into(),
    }
}

fn key_segment(segment: &str) -> String {
    let bare = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    match segment.bytes().all(bare) {
        true => segment.into(),
        false => quote(segment),
    }
}

pub fn generate_codex_server_config_overrides(
    wrapper_path: &str,
    socket_path: &str,
    profile: &str,
) -> Vec<String> {
    let wrapper = match wrapper_path.trim() {
        "" => "attn",
        wrapper => wrapper,
    };
    let environment = format!(
        "env {} {} {} ",
        shell_quote(&format!("{SHARED_PROFILE_ENV}={profile}")),
        shell_quote("ATTN_TERMINAL_ID="),
        shell_quote("ATTN_SESSION_ID="),
    );
    let mut overrides = hook_overrides(&|args| {
        let parts = [wrapper].into_iter().chain(args.iter().copied());
        let parts: Vec<String> = parts.map(shell_quote).collect();
        format!("{environment}{}", parts.join(" "))
    });
    let set = [
        (SHARED_PROFILE_ENV, profile),
        ("ATTN_TERMINAL_ID", ""),
        ("ATTN_SESSION_ID", ""),
        ("ATTN_AGENT", "codex"),
        ("ATTN_SOCKET_PATH", socket_path.trim()),
        ("ATTN_WRAPPER_PATH", wrapper),
    ];
    overrides.extend(
        set.map(|(name, value)| format!("shell_environment_policy.set.{name}={}", quote(value))),
    );
    overrides
}

struct Hook {
    event: &'static str,
    /// The event as Codex's trust list names it.
    event_key: &'static str,
    matcher: &'static str,
    command: String,
}

fn hook_overrides(command: &dyn Fn(&[&str]) -> String) -> Vec<String> {
    let hook = |event, event_key, matcher, args: &[&str]| Hook {
        event,
        event_key,
        matcher,
        command: command(args),
    };
    const STATE: &str = "_hook-state";
    let hooks = [
        hook(
            "SessionStart",
            "session_start",
            "startup|resume|clear|compact",
            &["_hook-session-start"],
        ),
        hook(
            "UserPromptSubmit",
            "user_prompt_submit",
            "",
            &[STATE, "working", "user_prompt_submit"],
        ),
        hook(
            "PermissionRequest",
            "permission_request",
            "*",
            &[STATE, "pending_approval"],
        ),
        hook("PreToolUse", "pre_tool_use", "*", &[STATE, "working"]),
        hook("PostToolUse", "post_tool_use", "*", &["_hook-tool-use"]),
        hook("Stop", "stop", "", &["_hook-stop"]),
    ];
    let mut overrides = vec![
        "features.hooks=true".into(),
        "features.terminal_resize_reflow=true".into(),
        trusted_hash_overrides(&hooks),
    ];
    overrides.extend(hooks.iter().map(Hook::group));
    overrides
}

impl Hook {
    fn group(&self) -> String {
        let command = quote(&self.command);
        let matcher = match self.matcher {
            "" => String::new(),
            matcher => format!("matcher = {}, ", quote(matcher)),
        };
        format!(
            "hooks.{}=[{{ {matcher}hooks = [{{ type = \"command\", command = {command}, timeout = 5 }}] }}]",
            self.event
        )
    }

    fn hash(&self) -> String {
        let mut group = json!({
            "event_name": self.event_key,
            "hooks": [{
                "async": false,
                "command": self.command,
                "timeout": 5,
                "type": "command",
            }],
        });
        if !self.matcher.is_empty() {
            group["matcher"] = self.matcher.into();
        }
        let written = golang::json(&group).unwrap_or_default();
        let mut hash = String::from("sha256:");
        for byte in Sha256::digest(written) {
            let _ = write!(hash, "{byte:02x}");
        }
        hash
    }
}

fn trusted_hash_overrides(hooks: &[Hook]) -> String {
    let trusted = hooks.iter().map(|hook| {
        let key = format!("/<session-flags>/config.toml:{}:0:0", hook.event_key);
        format!(
            "{} = {{ trusted_hash = {} }}",
            quote(&key),
            quote(&hook.hash())
        )
    });
    let trusted: Vec<String> = trusted.collect();
    format!("hooks.state={{ {} }}", trusted.join(", "))
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
