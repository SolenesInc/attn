use super::{Options, PINNED};

/// The CLI's environment as the SDK builds it: the caller's env option when given, which replaces the parent's, else
/// the parent's.
pub(super) struct Environ {
    pub vars: Vec<String>,
    replaced: bool,
    startup: bool,
}

impl Environ {
    pub fn new(o: &Options, host_env: &[String], startup: bool) -> Environ {
        Environ {
            vars: o.env.clone().unwrap_or_else(|| host_env.to_vec()),
            replaced: o.env.is_some(),
            startup,
        }
    }

    fn has(&self, key: &str) -> bool {
        self.vars.iter().any(|kv| is_of(kv, key))
    }

    fn has_non_empty(&self, key: &str) -> bool {
        self.vars.iter().any(|kv| {
            kv.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('='))
                .is_some_and(|value| !value.is_empty())
        })
    }

    fn has_any_case(&self, key: &str) -> bool {
        self.vars.iter().any(|kv| {
            let name = kv.split_once('=').map_or(kv.as_str(), |(name, _)| name);
            name.eq_ignore_ascii_case(key)
        })
    }

    pub fn set(&mut self, key: &str, value: &str) {
        self.unset(key);
        self.vars.push(format!("{key}={value}"));
    }

    fn set_if_unset(&mut self, key: &str, value: &str) {
        if !self.has(key) {
            self.set(key, value);
        }
    }

    fn set_if_empty(&mut self, key: &str, value: &str) {
        if !self.has_non_empty(key) {
            self.set(key, value);
        }
    }

    fn unset(&mut self, key: &str) {
        self.vars.retain(|kv| !is_of(kv, key));
    }
}

fn is_of(kv: &str, key: &str) -> bool {
    kv.strip_prefix(key)
        .is_some_and(|rest| rest.starts_with('='))
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolConfig {
    #[serde(
        deserialize_with = "super::opt::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub ask_user_question: Option<AskUserQuestionConfig>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AskUserQuestionConfig {
    #[serde(
        deserialize_with = "super::opt::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub preview_format: Option<String>,
}

pub const PREVIEW_FORMAT_MARKDOWN: &str = "markdown";
pub const PREVIEW_FORMAT_HTML: &str = "html";

pub const ENTRYPOINT_SDK: &str = "sdk-ts";

pub(super) fn env_left_alone(_o: &Options, _e: &mut Environ) {}

pub(super) fn env_bun_enable_crash_reporting(_o: &Options, e: &mut Environ) {
    if !e.has_non_empty("BUN_ENABLE_CRASH_REPORTING") && !e.has_non_empty("BUN_CRASH_REPORT_URL") {
        e.set("BUN_ENABLE_CRASH_REPORTING", "0");
    }
}

pub(super) fn env_claude_agent_sdk_version(_o: &Options, e: &mut Environ) {
    e.set_if_empty("CLAUDE_AGENT_SDK_VERSION", PINNED.sdk);
}

pub(super) fn env_claude_code_agent_progress_summaries(_o: &Options, e: &mut Environ) {
    if !e.replaced {
        e.unset("CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES");
    }
}

pub(super) fn env_claude_code_entrypoint(_o: &Options, e: &mut Environ) {
    e.set_if_empty("CLAUDE_CODE_ENTRYPOINT", ENTRYPOINT_SDK);
}

pub(super) fn env_claude_code_question_extended(_o: &Options, e: &mut Environ) {
    if !e.replaced {
        e.unset("CLAUDE_CODE_QUESTION_EXTENDED");
    }
}

pub(super) fn env_claude_code_question_optional_descriptions(_o: &Options, e: &mut Environ) {
    if !e.replaced {
        e.unset("CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS");
    }
}

pub(super) fn env_claude_code_question_preview_format(o: &Options, e: &mut Environ) {
    let format = o
        .tool_config
        .as_ref()
        .and_then(|config| config.ask_user_question.as_ref())
        .and_then(|question| question.preview_format.as_ref());
    if let Some(format) = format {
        e.set("CLAUDE_CODE_QUESTION_PREVIEW_FORMAT", format);
    }
}

pub(super) fn env_claude_code_sdk_reads_session_state(_o: &Options, e: &mut Environ) {
    if !e.has_any_case("CLAUDE_CODE_SDK_READS_SESSION_STATE") {
        e.set("CLAUDE_CODE_SDK_READS_SESSION_STATE", "1");
    }
}

pub(super) fn env_claude_code_sdk_reads_startup_marks(_o: &Options, e: &mut Environ) {
    if e.startup {
        e.set_if_unset("CLAUDE_CODE_SDK_READS_STARTUP_MARKS", "1");
    }
}

pub(super) fn env_debug(_o: &Options, e: &mut Environ) {
    e.unset("DEBUG");
}

pub(super) fn env_node_options(_o: &Options, e: &mut Environ) {
    e.unset("NODE_OPTIONS");
}

pub(super) fn env_no_default_current_directory_in_exe_path(_o: &Options, e: &mut Environ) {
    if !e.replaced {
        e.set("NoDefaultCurrentDirectoryInExePath", "1");
    }
}
