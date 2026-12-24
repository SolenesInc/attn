//! Supervises the server of a harness, one for each profile, which several sessions use at once.

mod instance;
mod recover;
mod subprocess;
mod supervisor;
#[cfg(test)]
mod tests;

pub use instance::{Instance, RestartState, Spec};
pub use recover::{
    ServerProcesses, recover_processes, recover_views, reload_terminal, reload_terminals,
};
pub use subprocess::{Stopping, Subprocess, SubprocessTimes, TailBuffer, run_subprocess};
pub use supervisor::{
    Adopted, After, Config, EnsureOps, Ensured, Lease, Probe, Server, Supervisor, Swapped, Waited,
    acquire_lease, acquire_lease_on, drift_pending, ensure, idle_soon, instance, kill_process,
    poll_ready, reconcile_all_when_quiet, reconcile_when_quiet, release_if_idle, request_restart,
    running, stop_process, terminal_exited,
};

use std::io::ErrorKind;

use attn_harness::harness::TerminalID;
use attn_harness::{Error, cause};
use attn_rt::files::Fs;
use sha2::{Digest, Sha256};

fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn profile_key(profile: &str) -> String {
    hexadecimal(&Sha256::digest(profile.as_bytes())[..4])
}

pub fn terminal_id(prefix: &str, profile: &str) -> TerminalID {
    format!("{prefix}{}", profile_key(profile))
}

pub fn digest<T: AsRef<str>>(parts: &[T]) -> String {
    let parts: Vec<&str> = parts.iter().map(AsRef::as_ref).collect();
    hexadecimal(&Sha256::digest(parts.join("\0").as_bytes()))
}

/// Empty when there is none.
pub fn read_config_hash(fs: &Fs, path: &str) -> std::io::Result<String> {
    match fs.read(path) {
        Ok(raw) => Ok(String::from_utf8_lossy(&raw).trim().into()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err),
    }
}

pub fn write_config_hash(fs: &Fs, path: &str, hash: &str) -> std::io::Result<()> {
    fs.write(path, hash, 0o600)
}

pub fn last_line(text: &str) -> &str {
    let text = text.trim();
    text.rsplit('\n').next().unwrap_or(text).trim()
}

/// Go's errors.Is(err, os.ErrNotExist).
fn not_found(err: &Error) -> bool {
    cause::<std::io::Error>(&**err).is_some_and(|err| err.kind() == ErrorKind::NotFound)
}
