//! Starts, replaces and stops the daemon of an instance, and what a starting daemon tells whoever started it.

mod birth_env;
mod ensure;
mod handoff;
mod holder;
mod stop;
mod stop_note;
mod unit;

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use attn_foundation::config;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};

pub use birth_env::birth_env;
pub use ensure::{EnsureResult, HEALTH_TIMER, NotRunning, STARTUP_TIMEOUT, ensure};
pub use handoff::{
    HarnessListeners, StartupSignal, close_on_exec, exit_when_harness_goes, take_harness_listeners,
    take_startup_signal,
};
pub use stop::{NON_DAEMON_HOLDER, StopError, StopResult, is_held, stop};
pub use stop_note::{
    StopNote, read_stop_note, remove_stop_note, write_file_atomically, write_stop_note,
};
pub use unit::{home_unit_name, home_unit_path, home_unit_text, take_home_unit_start};

const READY_FD_ENV: &str = "ATTN_DAEMON_READY_FD";
const HARNESS_WS_LISTENER_FD_ENV: &str = "ATTN_HARNESS_WS_LISTENER_FD";
const HARNESS_LIFELINE_FD_ENV: &str = "ATTN_HARNESS_LIFELINE_FD";
const HOME_UNIT_ENV: &str = "ATTN_HOME_UNIT";

fn flock(file: &File, how: libc::c_int) -> std::io::Result<()> {
    if unsafe { libc::flock(file.as_raw_fd(), how) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// An open file with a lock that is released when it is dropped.
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = flock(&self.0, libc::LOCK_UN);
    }
}

fn open_lock(fs: &Fs, path: &str) -> Result<File, PathError> {
    let mut how = OpenOptions::new();
    how.read(true).write(true).create(true).mode(0o644);
    fs.open(&how, path)
        .map_err(|err| PathError::new("open", path, err))
}

/// Whether no daemon holds the lock of the pid file.
fn pid_lock_available(fs: &Fs) -> Result<bool, String> {
    let file =
        open_lock(fs, &config::pid_path()).map_err(|err| format!("open daemon pid lock: {err}"))?;
    match flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
        Ok(()) => {
            drop(Locked(file));
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
        Err(err) => Err(format!("probe daemon pid lock: {}", os_error(&err))),
    }
}

/// Signal 0 only asks whether the process is there.
fn kill(pid: i32, signal: libc::c_int) -> std::io::Result<()> {
    if unsafe { libc::kill(pid, signal) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn is_gone(killed: &std::io::Result<()>) -> bool {
    let err = killed.as_ref().err();
    err.is_some_and(|err| err.raw_os_error() == Some(libc::ESRCH))
}

fn is_own_process_tree(pid: i32) -> bool {
    let own = i32::try_from(std::process::id()).unwrap_or_default();
    pid == own || pid == unsafe { libc::getppid() }
}

/// The process's environment, without entries that are not UTF-8.
fn environ() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some([name.to_str()?, value.to_str()?].join("=")))
        .collect()
}
