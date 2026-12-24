use attn_foundation::embedfiles;
use attn_foundation::unixsock::{SocketDirKind, socket_dir as unix_socket_dir};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;

macro_rules! mod_files {
    ($($path:literal),*) => {
        [$(($path, include_bytes!(concat!("../../../internal/claudemod/mod/", $path)).as_slice())),*]
    };
}

const FILES: [(&str, &[u8]); 4] = mod_files![
    ".claude-plugin/plugin.json",
    "hooks/hooks.json",
    "hooks/register.tsx",
    "types/index.d.ts"
];

const SOCKET_NAME: &str = "claude-mod.sock";

pub const POLL_HOLD_TIMER: &str = "claude-mod-poll-hold";
pub const REACH_TIMER: &str = "claude-mod-reach";
pub const ACK_TIMER: &str = "claude-mod-ack";
pub const FIRST_POLL_TIMER: &str = "claude-mod-first-poll";
pub const GRACE_TIMER: &str = "claude-mod-grace";

/// Tags the step clock receipt that a mod's poll waits in the daemon with nothing to take.
pub fn waiting_receipt(instance: &str) -> String {
    format!("claude-mod-waiting:{instance}")
}

/// Tags the step clock receipt that a mod's poll ended, so the mod is away until it polls again.
pub fn away_receipt(instance: &str) -> String {
    format!("claude-mod-away:{instance}")
}

pub fn dir(data_dir: &str) -> String {
    filepath::join(&[data_dir, "claude-mod"])
}

pub fn socket_dir(data_dir: &str) -> String {
    unix_socket_dir(SocketDirKind::ClaudeMod, data_dir)
}

pub fn socket_path(data_dir: &str) -> String {
    filepath::join(&[&socket_dir(data_dir), SOCKET_NAME])
}

pub fn install(fs: &Fs, dir: &str) -> Result<(), String> {
    embedfiles::install(fs, dir, &FILES, 0o644)
}
