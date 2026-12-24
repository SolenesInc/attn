mod launch;
mod login_shell;
mod shell_startup;

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

pub use attn_ptyhost::ptyworker::{AttachBlock, KittyPlacement, SetThemeParams as TerminalTheme};
pub use launch::{Machine, PreparedLaunch, SpawnOptions, prepare_launch, resolve_command_path};
pub use login_shell::{SHELL_ENV_TIMEOUT, read_login_shell_env, user_login_shell};
pub use shell_startup::shell_integration_expected;

pub const SOURCE_WORKER_INFO: &str = "worker_info";
pub const SOURCE_HEARTBEAT: &str = "heartbeat";
pub const SOURCE_PROGRAM_STATUS: &str = "program_status";
pub const SOURCE_UNKNOWN: &str = "unknown";

pub const PROGRAM_WORKING: &str = "working";
pub const PROGRAM_BLOCKED: &str = "blocked";
pub const PROGRAM_BLOCKED_PERMISSION: &str = "blocked_permission";
pub const PROGRAM_BLOCKED_QUESTION: &str = "blocked_question";
pub const PROGRAM_BLOCKED_AUTH: &str = "blocked_auth";
pub const PROGRAM_DONE: &str = "done";
pub const PROGRAM_IDLE: &str = "idle";
pub const PROGRAM_ERROR: &str = "error";
pub const PROGRAM_CLEAR: &str = "clear";

/// What a terminal showed about its program. The source is text, because a host of another build can name a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub source: String,
    pub claim: String,
    pub detail: String,
    pub at: SystemTime,
}

pub fn claims_protocol_state(source: &str) -> bool {
    source != SOURCE_HEARTBEAT && source != SOURCE_PROGRAM_STATUS
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewportSnapshot {
    pub payload: Vec<u8>,
    pub text: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenSnapshotInfo {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub running: bool,
    pub screen: Option<ViewportSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KittyImageFormat {
    Rgb,
    Rgba,
    GrayAlpha,
    Gray,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KittyImage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub format: KittyImageFormat,
    pub generation: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextBlock {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub output: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadTextInfo {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<TextBlock>,
    pub prompt_expected: bool,
    pub integration_seen: bool,
    pub at_prompt: bool,
    pub last_block_id: u64,
    pub prompt_block_id: u64,
    pub last_line_id: u64,
    pub prompts: u64,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaitBlockParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_block_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub past_prompt_block_id: Option<u64>,
    pub until: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub first_prompt: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub after_line_id: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub past_prompts: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub tail_lines: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaitBlockResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<TextBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<TextLine>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLine {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}
