mod shared_host;
mod shared_host_artifacts;
mod worker;

use std::path::PathBuf;
use std::sync::Arc;

use attn_rt::BoxFuture;
use serde::Serialize;

use crate::pty::{ExitInfo, Observation};
use crate::ptyworker::{AttachBlock, KittyPlacement};

pub use worker::{Stream, WorkerBackend};

#[derive(Debug, Clone, Default)]
pub struct SpawnOptions {
    pub host_name: String,
    pub id: String,
    pub cwd: String,
    pub agent: String,
    pub label: String,
    pub cols: u16,
    pub rows: u16,
    pub theme: TerminalTheme,
    pub shell: String,
    pub daemon_env: Vec<String>,
    pub lifecycle_id: String,
    pub login_shell_env: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TerminalTheme {
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub ansi_palette: [String; 16],
}

#[derive(Debug, Clone, Default)]
pub struct AttachInfo {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub pid: i64,
    pub running: bool,
    pub ghostty_snapshot_b64: String,
    pub ghostty_snapshot_format: String,
    pub ghostty_blocks: Vec<AttachBlock>,
    pub ghostty_placements: Vec<KittyPlacement>,
    pub ghostty_scrollback_truncated: bool,
}

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone, Copy)]
pub struct ResizeResult {
    pub stream_ordered: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RecoveryReport {
    pub recovered: usize,
    pub pruned: usize,
    pub missing: usize,
    pub failed: usize,
}

/// What Go passes as SetExitHandler, SetStateHandler, SetTitleHandler and OnTerminalBuild.
/// They write to the store in Go, so here they are futures.
pub trait Hooks: Send + Sync + 'static {
    fn on_exit(&self, info: ExitInfo) -> BoxFuture<()>;
    fn on_state(&self, id: String, observation: Observation) -> BoxFuture<()>;
    fn on_title(&self, id: String, title: String) -> BoxFuture<()>;
    fn on_terminal_build(&self, id: String) -> BoxFuture<()>;
}

pub type Logf = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone)]
pub struct WorkerBackendConfig {
    pub data_root: PathBuf,
    pub daemon_instance_id: String,
    pub binary_path: Option<PathBuf>,
    pub logf: Logf,
}
