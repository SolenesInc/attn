use attn_foundation::launchcontract::{PreparedLaunchAttempt, UnattendedLaunchSpec};
use attn_rt::gojson::is_default;
use attn_rt::golang::zero_if_null;
use serde::{Deserialize, Serialize};

use crate::ptyworker::SetThemeParams;

pub const RUNTIME_KIND: &str = "rust_host";

pub const METHOD_SPAWN: &str = "spawn";
pub const METHOD_COMMIT: &str = "commit";
pub const METHOD_HOST_INFO: &str = "host_info";
pub const METHOD_WATCH_ALL: &str = "watch_all";
pub const METHOD_SHUTDOWN: &str = "shutdown";
pub const METHOD_HANDOVER: &str = "handover";

pub const CAPABILITY_PROBE_CHILD: &str = "probe_child";
pub const CAPABILITY_HANDOVER: &str = "handover";
pub const PROBE_CHILD_FLAG: &str = "--probe-child";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandoverParams {
    pub executable: String,
    pub generation: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandoverResult {
    pub terminals: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnParams {
    pub session_id: String,
    pub agent: String,
    pub cwd: String,
    #[serde(skip_serializing_if = "is_default")]
    pub label: String,
    #[serde(skip_serializing_if = "is_default")]
    pub lifecycle_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub title_signals: String,
    pub cols: u16,
    pub rows: u16,

    pub theme: SetThemeParams,

    #[serde(deserialize_with = "zero_if_null")]
    pub attempts: Vec<PreparedLaunchAttempt>,

    #[serde(skip_serializing_if = "is_default")]
    pub yolo_mode: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub approval_route: String,
    #[serde(skip_serializing_if = "is_default")]
    pub executable: String,
    #[serde(skip_serializing_if = "is_default")]
    pub claude_executable: String,
    #[serde(skip_serializing_if = "is_default")]
    pub codex_executable: String,
    #[serde(skip_serializing_if = "is_default")]
    pub model: String,
    #[serde(skip_serializing_if = "is_default")]
    pub effort: String,
    #[serde(skip_serializing_if = "is_default")]
    pub unattended_launch: UnattendedLaunchSpec,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommitParams {
    pub session_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnResult {
    pub host_pid: i32,
    pub child_pid: i32,
    pub attempt_index: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostInfoResult {
    pub host_pid: i32,
    #[serde(deserialize_with = "zero_if_null")]
    pub session_ids: Vec<String>,
    pub snapshot_format: String,
    #[serde(
        deserialize_with = "zero_if_null",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub capabilities: Vec<String>,
}
