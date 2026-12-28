//! The daemon's side of the host that holds its terminals: it starts the host, talks to it, watches it, and replaces it by a
//! newer build.

mod error;
mod link;
mod shared_host;
mod shared_host_artifacts;
mod shared_host_handover;
mod stream;
mod worker;

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::launchcontract::{ApprovalRoute, UnattendedLaunchSpec};
use attn_foundation::launchmodel::LaunchModel;
use attn_ptyhost::ptyworker::{AttachBlock, KittyPlacement};
use attn_rt::BoxFuture;
use attn_rt::files::Fs;
use attn_rt::golang::quote;
use attn_rt::golang::text::{PathError, equal_fold};
use serde::{Deserialize, Deserializer, Serialize};

use crate::pty::{self, Observation, TerminalTheme};

pub use error::{Error, Kind};
pub use shared_host_artifacts::SharedArtifactRejection;
pub use stream::Stream;
pub use worker::WorkerBackend;

/// Go writes null for a list that has nothing.
fn list<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

/// The home sends it to the terminal's machine as JSON, which adds the theme and the environments.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SpawnOptions {
    pub host_name: String,
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "CWD")]
    pub cwd: String,
    pub agent: String,
    pub label: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(rename = "ResumeSessionID")]
    pub resume_session_id: String,
    pub resume_picker: bool,
    pub yolo_mode: bool,
    #[serde(skip)]
    pub theme: TerminalTheme,
    pub executable: String,
    pub launch_executable: String,
    pub claude_executable: String,
    pub codex_executable: String,
    pub codex_remote: String,
    pub agent_login_shell: bool,
    pub title_signals: String,
    #[serde(deserialize_with = "list")]
    pub agent_argv: Vec<String>,
    pub shell: String,
    #[serde(deserialize_with = "list")]
    pub agent_env: Vec<String>,
    #[serde(rename = "ExternalCWD")]
    pub external_cwd: String,
    #[serde(skip)]
    pub daemon_env: Vec<String>,
    #[serde(rename = "LifecycleID")]
    pub lifecycle_id: String,
    #[serde(skip)]
    pub login_shell_env: Vec<String>,
    pub auto_approve: bool,
    pub approval_route: String,
    pub model: LaunchModel,
    pub effort: String,
    pub context_window_cap: i64,
    pub unattended_launch: UnattendedLaunchSpec,
}

impl SpawnOptions {
    pub fn pty(&self) -> pty::SpawnOptions {
        pty::SpawnOptions {
            host_name: self.host_name.clone(),
            id: self.id.clone(),
            cwd: self.cwd.clone(),
            agent: self.agent.clone(),
            agent_login_shell: self.agent_login_shell,
            agent_argv: self.agent_argv.clone(),
            shell: self.shell.clone(),
            agent_env: self.agent_env.clone(),
            external_cwd: self.external_cwd.clone(),
            daemon_env: self.daemon_env.clone(),
            login_shell_env: self.login_shell_env.clone(),
        }
    }

    pub fn validate(&self, fs: &Fs) -> Result<(), Error> {
        if self.cwd.trim().is_empty() {
            return Err(Error::new("missing cwd"));
        }
        self.validate_unattended().map_err(Error::new)?;
        let pty = self.pty();
        let directory = pty.working_directory();
        let info = fs.metadata(directory).map_err(|err| {
            let why = Error::from(PathError::new("stat", directory, err));
            why.within(&format!("working directory {}", quote(directory)))
        })?;
        if !info.is_dir() {
            let directory = quote(directory);
            return Err(Error::new(format!(
                "working directory {directory} is not a directory"
            )));
        }
        Ok(())
    }

    fn validate_unattended(&self) -> Result<(), String> {
        let route = &self.approval_route;
        if !route.is_empty() && ApprovalRoute::read(route).is_none() {
            return Err(format!("invalid approval route {}", quote(route)));
        }
        let launch = &self.unattended_launch;
        if !launch.is_zero() {
            launch.validate()?;
            if !equal_fold(self.agent.trim(), launch.agent.trim()) {
                let (launched, spawned) = (quote(&launch.agent), quote(&self.agent));
                return Err(format!(
                    "unattended launch agent {launched} does not match spawn agent {spawned}"
                ));
            }
            let given = [self.model.id(), &self.effort, &self.executable];
            if self.auto_approve || given.iter().any(|value| !value.trim().is_empty()) {
                return Err(
                    "unattended launch policy must not be duplicated in spawn options".into(),
                );
            }
        }
        let want = ApprovalRoute::resolve(self.yolo_mode, self.auto_approve, launch).as_str();
        if !route.is_empty() && route != want {
            return Err(format!(
                "approval route {} does not match effective launch route {}",
                quote(route),
                quote(want)
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttachInfo {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub pid: i32,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<String>,
    pub ghostty_snapshot: Vec<u8>,
    pub ghostty_snapshot_format: String,
    pub ghostty_blocks: Vec<AttachBlock>,
    pub ghostty_placements: Vec<KittyPlacement>,
    pub ghostty_scrollback_truncated: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AttachOptions {
    pub omit_replay: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OutputEvent {
    Output {
        data: Vec<u8>,
        seq: u32,
    },
    Desync {
        reason: String,
    },
    Resize {
        cols: u16,
        rows: u16,
        xpixel: u16,
        ypixel: u16,
    },
    Placements {
        seq: u32,
        placements: Vec<KittyPlacement>,
    },
}

impl OutputEvent {
    pub fn kind(&self) -> &'static str {
        match self {
            OutputEvent::Output { .. } => "output",
            OutputEvent::Desync { .. } => "desync",
            OutputEvent::Resize { .. } => "resize",
            OutputEvent::Placements { .. } => "kitty_placements",
        }
    }

    pub fn seq(&self) -> u32 {
        match self {
            OutputEvent::Output { seq, .. } | OutputEvent::Placements { seq, .. } => *seq,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResizeResult {
    pub changed: bool,
    pub stream_ordered: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionInfo {
    pub session_id: String,
    pub agent: String,
    pub cwd: String,
    pub running: bool,
    pub state: String,
    pub title: String,
    pub last_signal: Option<Observation>,
    pub cols: u16,
    pub rows: u16,
    pub pid: i32,
    pub last_seq: u32,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    pub recovered: usize,
    pub pruned: usize,
    pub missing: usize,
    pub failed: usize,
}

pub const RUNTIME_LOST_SIGNAL: &str = "worker_unreachable";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExitInfo {
    pub id: String,
    pub exit_code: i32,
    pub signal: String,
    pub lifecycle_id: String,
}

impl ExitInfo {
    pub fn runtime_lost(&self) -> bool {
        self.signal == RUNTIME_LOST_SIGNAL
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SessionLaunchParams {
    pub recorded: bool,
    pub yolo_mode: bool,
    pub approval_route: String,
    pub executable: String,
    pub claude_executable: String,
    pub codex_executable: String,
    pub model: LaunchModel,
    pub effort: String,
    pub unattended_launch: UnattendedLaunchSpec,
}

/// What the backend tells the daemon. An exit is told in a task of its own. The others are awaited where they happen, so the
/// next event of that host waits for them.
pub trait Hooks: Send + Sync + 'static {
    fn on_exit(&self, info: ExitInfo) -> BoxFuture<()>;
    fn on_state(&self, id: String, observation: Observation) -> BoxFuture<()>;
    fn on_title(&self, id: String, title: String) -> BoxFuture<()>;
    fn on_terminal_build(&self, id: String) -> BoxFuture<()>;
    fn on_shared_artifact_rejected(
        &self,
        rejection: SharedArtifactRejection,
    ) -> BoxFuture<Result<(), String>>;
}

pub type Logf = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone)]
pub struct WorkerBackendConfig {
    pub data_root: String,
    pub daemon_instance_id: String,
    /// Empty for the host program that lies beside this one.
    pub binary_path: String,
    pub logf: Logf,
    /// Whether attn has a harness of that name.
    pub known_agent: fn(&str) -> bool,
}

/// A time that a host wrote. Go's zero time counts as none.
fn observed_at(text: &str) -> Option<SystemTime> {
    let zero = attn_rt::golang::parse_rfc3339("0001-01-01T00:00:00Z");
    attn_rt::golang::parse_rfc3339(text).filter(|at| Some(*at) != zero)
}
