use std::time::Duration;

use attn_foundation::config;
use attn_rt::files::Fs;
use tokio::signal::unix::{SignalKind, signal};

// The rule's numbers, not measured yet: the results file records what they cost.
pub const MAX_WORKER_THREADS: usize = 4;

pub const MAX_BLOCKING_THREADS: usize = 16;

// The deepest that a debug build used was 2.2 MB, to close the last tile of a shared Codex session. Memory is taken when used.
pub const WORKER_STACK: usize = 16 << 20;

pub const THREAD_KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Makes a write past the file size limit fail like one on a full disk, where the signal would end the daemon. The programs
/// it starts keep the system's default.
pub fn outlive_file_size_limit() -> std::io::Result<()> {
    signal(SignalKind::from_raw(libc::SIGXFSZ)).map(drop)
}

pub fn preflight(fs: &Fs) -> Result<(), String> {
    config::validate_instance()?;
    attn_foundation::pathutil::ensure_gui_path(fs);
    config::validate_instance_routing(fs)?;
    config::validate_daemon_isolation(fs, &config::socket_path())
}
