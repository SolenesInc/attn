use std::time::SystemTime;

use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_rt::files::Fs;
use attn_rt::gojson::is_default;
use attn_rt::golang;
use serde::{Deserialize, Serialize};

use crate::records::{self, ReadError, Step};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegistryEntry {
    pub version: i32,
    pub daemon_instance_id: String,
    pub session_id: String,
    pub worker_pid: i32,
    pub child_pid: i32,
    pub socket_path: String,
    pub agent: String,
    pub cwd: String,
    pub started_at: String,
    pub control_token: String,

    #[serde(skip_serializing_if = "is_default")]
    pub launch_params_recorded: bool,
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

impl RegistryEntry {
    /// An entry of a process that starts now. The caller names the process.
    #[expect(
        clippy::disallowed_methods,
        reason = "it is when a real process started, read by later processes"
    )]
    pub fn starting_now() -> RegistryEntry {
        RegistryEntry {
            version: 1,
            started_at: golang::rfc3339(SystemTime::now()),
            ..RegistryEntry::default()
        }
    }
}

pub fn write_registry_atomic(fs: &Fs, path: &str, entry: &RegistryEntry) -> Result<(), String> {
    records::write_atomic(fs, path, entry).map_err(|(step, why)| {
        let what = match step {
            Step::Folder => "create registry dir",
            Step::Encode => "marshal registry entry",
            Step::Write => "write temp registry",
            Step::Publish => "rename registry file",
        };
        format!("{what}: {why}")
    })
}

pub fn read_registry(fs: &Fs, path: &str) -> Result<RegistryEntry, ReadError> {
    records::read(fs, path).map_err(|err| err.within("unmarshal registry"))
}
