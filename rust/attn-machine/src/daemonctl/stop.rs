use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::time::Duration;

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self};

use super::holder::pid_holds_pid_file;
use super::stop_note::{remove_stop_note, write_stop_note};
use super::unit::{installed_home_unit_for, stop_home_unit};
use super::{Locked, flock, is_gone, is_own_process_tree, kill};

const SIGTERM_WAIT: Duration = Duration::from_secs(5);
const SIGKILL_WAIT: Duration = Duration::from_secs(2);
const GONE_POLL: Duration = Duration::from_millis(50);

/// Written into the pid file by a process that holds the daemon's lock and is no daemon.
pub const NON_DAEMON_HOLDER: &str = "non-daemon-holder";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopResult {
    pub stopped: bool,
    /// It did not end when asked, and was killed.
    pub forced: bool,
    pub pid: i32,
    /// Why there was nothing to stop.
    pub note: String,
    pub stop_note_err: Option<String>,
}

fn not_running(why: impl std::fmt::Display) -> StopResult {
    StopResult {
        note: format!("not running ({why})"),
        ..StopResult::default()
    }
}

enum Holder {
    None(&'static str),
    /// What the pid file says.
    Some(String),
}

fn find_holder(fs: &Fs, pid_path: &str) -> Result<Holder, String> {
    let mut how = OpenOptions::new();
    let file = match fs.open(how.read(true).write(true), pid_path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(Holder::None("no pid file"));
        }
        Err(err) => {
            let err = PathError::new("open", pid_path, err);
            return Err(format!("could not open pid file: {err}"));
        }
    };
    match flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
        Ok(()) => {
            drop(Locked(file));
            return Ok(Holder::None("stale pid file"));
        }
        Err(err) if err.kind() == ErrorKind::WouldBlock => {}
        Err(err) => {
            let err = os_error(&err);
            return Err(format!("cannot determine daemon state: {err}"));
        }
    }
    let said = fs.read(pid_path).map_err(|err| {
        let err = PathError::new("open", pid_path, err);
        format!("could not read pid file: {err}")
    })?;
    Ok(Holder::Some(String::from_utf8_lossy(&said).trim().into()))
}

/// Whether a daemon holds the lock of a pid file.
pub fn is_held(fs: &Fs, pid_path: &str) -> bool {
    matches!(find_holder(fs, pid_path), Ok(Holder::Some(_)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopError {
    OwnProcessTree(String),
    Other(String),
}

impl StopError {
    pub fn is_own_process_tree(&self) -> bool {
        matches!(self, StopError::OwnProcessTree(_))
    }
}

impl std::fmt::Display for StopError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StopError::OwnProcessTree(text) | StopError::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for StopError {}

impl From<String> for StopError {
    fn from(text: String) -> StopError {
        StopError::Other(text)
    }
}

/// Stops the daemon that holds the lock of a pid file: asks it, and kills it when it does not end.
pub async fn stop(pid_path: &str, reason: &str) -> Result<StopResult, StopError> {
    let at = pid_path.to_string();
    let (unit, holder) = files::run(move |fs| {
        let unit = installed_home_unit_for(fs, &filepath::dir(&at));
        (unit, find_holder(fs, &at))
    })
    .await;
    let said = match holder? {
        Holder::Some(said) => said,
        Holder::None(why) => {
            if let Some(unit) = unit {
                stop_home_unit(&unit).await?;
            }
            return Ok(not_running(why));
        }
    };
    if said == NON_DAEMON_HOLDER {
        return Ok(not_running(
            "daemon lock held by another attn process, e.g. a database restore in progress",
        ));
    }
    let pid: Option<i32> = said.parse().ok().filter(|pid| *pid > 0);
    let pid = pid.ok_or_else(|| format!("malformed pid file {}", golang::quote(&said)))?;
    if is_own_process_tree(pid) {
        return Err(StopError::OwnProcessTree(format!(
            "refusing to stop pid {pid}: it is this command's own process tree"
        )));
    }
    let holds = pid_holds_pid_file(pid, pid_path).await;
    let holds =
        holds.map_err(|err| format!("could not verify pid {pid} holds the daemon lock: {err}"))?;
    if !holds {
        return Ok(not_running(format!(
            "pid {pid} does not hold the daemon lock — if a daemon is starting up right now, retry in a moment"
        )));
    }
    let (at, reason) = (pid_path.to_string(), reason.to_string());
    let noted = files::run(move |fs| write_stop_note(fs, &at, pid, &reason)).await;
    let stopped = StopResult {
        stopped: true,
        pid,
        stop_note_err: noted.err(),
        ..StopResult::default()
    };
    if let Some(unit) = unit {
        stop_home_unit(&unit).await?;
        if is_gone(&kill(pid, 0)) {
            return Ok(stopped);
        }
    }
    let asked = kill(pid, libc::SIGTERM);
    if is_gone(&asked) {
        let at = pid_path.to_string();
        files::run(move |fs| remove_stop_note(fs, &at)).await?;
        return Ok(not_running("stale pid file"));
    }
    asked.map_err(|err| format!("SIGTERM pid {pid} failed: {}", os_error(&err)))?;
    if gone_within(pid, SIGTERM_WAIT).await {
        return Ok(stopped);
    }
    let _ = kill(pid, libc::SIGKILL);
    if gone_within(pid, SIGKILL_WAIT).await {
        return Ok(StopResult {
            forced: true,
            ..stopped
        });
    }
    Err(StopError::Other(format!(
        "pid {pid} did not exit after SIGKILL"
    )))
}

async fn gone_within(pid: i32, limit: Duration) -> bool {
    attn_rt::realtime::poll_until(limit, GONE_POLL, || async move {
        is_gone(&kill(pid, 0)).then_some(())
    })
    .await
    .is_some()
}
