//! Records of the processes that a daemon started, and the reaping of those that outlived it.

use std::time::{Duration, SystemTime};

use attn_rt::Clock;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self, filepath};
use serde::{Deserialize, Serialize};

const ENTRY_VERSION: i64 = 1;
const GONE_DEADLINE_TIMER: &str = "procreap-gone-deadline";
const GONE_POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub version: i64,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub id: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub pid: i32,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub pgid: i32,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub command: Vec<String>,
    /// Empty when the process could not be asked, and then nothing will reap it.
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub process_start_time: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub started_at: String,
}

impl Entry {
    #[expect(
        clippy::disallowed_methods,
        reason = "it is when a real process started, read by later processes"
    )]
    pub fn new(fs: &Fs, id: &str, pid: i32, pgid: i32, command: &[String]) -> Entry {
        Entry {
            version: ENTRY_VERSION,
            id: id.into(),
            pid,
            pgid,
            command: command.into(),
            process_start_time: process_start_time(fs, pid).unwrap_or_default(),
            started_at: golang::rfc3339(SystemTime::now()),
        }
    }

    pub fn write(&self, fs: &Fs, path: &str) -> Result<(), String> {
        filepath::mkdir_all(fs, &filepath::dir(path), 0o755)
            .map_err(|err| format!("create process registry dir: {err}"))?;
        let encoded =
            golang::json(self).map_err(|err| format!("encode process registry entry: {err}"))?;
        let staged = format!("{path}.tmp");
        fs.write(&staged, encoded, 0o600).map_err(|err| {
            let err = PathError::new("open", &staged, err);
            format!("write process registry entry: {err}")
        })?;
        fs.rename(&staged, path).map_err(|err| {
            let why = os_error(&err);
            format!("commit process registry entry: rename {staged} {path}: {why}")
        })
    }

    pub fn read(fs: &Fs, path: &str) -> Result<Entry, String> {
        let raw = fs
            .read(path)
            .map_err(|err| PathError::new("open", path, err).to_string())?;
        let entry: Entry = serde_json::from_str(&golang::tolerant_json(&raw))
            .map_err(|err| format!("decode process registry entry {path}: {err}"))?;
        if entry.version != ENTRY_VERSION {
            return Err(format!(
                "process registry entry {path} has version {}, want {ENTRY_VERSION}",
                entry.version
            ));
        }
        Ok(entry)
    }
}

/// An entry that is not there is removed already.
pub fn remove_entry(fs: &Fs, path: &str) -> Result<(), PathError> {
    match fs.remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(PathError::new("remove", path, err))
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReapOutcome {
    Terminated,
    Killed,
    AlreadyGone,
    Unidentified,
    Survived,
    Unreadable,
}

impl ReapOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ReapOutcome::Terminated => "terminated",
            ReapOutcome::Killed => "killed",
            ReapOutcome::AlreadyGone => "already gone",
            ReapOutcome::Unidentified => "unidentified",
            ReapOutcome::Survived => "survived",
            ReapOutcome::Unreadable => "unreadable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReapResult {
    pub id: String,
    pub pid: i32,
    pub outcome: ReapOutcome,
    pub path: String,
    pub err: Option<String>,
}

/// Ends the process of every record in the folder, one after another. A process that is not the one recorded is left
/// alone.
pub async fn reap_dir(clock: &Clock, dir: &str, grace: Duration) -> Vec<ReapResult> {
    let listed = dir.to_string();
    let paths = files::run(move |fs| {
        let found = fs.list(listed).unwrap_or_default();
        let mut paths: Vec<String> = found
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .filter(|path| path.ends_with(".json"))
            .collect();
        paths.sort();
        paths
    })
    .await;

    let mut results = Vec::with_capacity(paths.len());
    for path in paths {
        let read = path.clone();
        let entry = files::run(move |fs| Entry::read(fs, &read)).await;
        let (id, pid, (outcome, err)) = match entry {
            Err(err) => {
                let id = filepath::base(&path).to_string();
                (id, 0, (ReapOutcome::Unreadable, Some(err)))
            }
            Ok(entry) => {
                let (id, pid) = (entry.id.clone(), entry.pid);
                (id, pid, reap(clock, entry, grace).await)
            }
        };
        results.push(ReapResult {
            id,
            pid,
            outcome,
            path,
            err,
        });
    }
    results
}

type Reaped = (ReapOutcome, Option<String>);

async fn reap(clock: &Clock, entry: Entry, grace: Duration) -> Reaped {
    let (pid, pgid) = (entry.pid, entry.pgid);
    let leads_group = pgid == pid && pid > 0;
    if let Some(ended) = files::run(move |fs| terminate(fs, &entry, leads_group)).await {
        return ended;
    }
    let mut outcome = ReapOutcome::Terminated;
    if !wait_for_gone(clock, pid, grace).await {
        if leads_group {
            sweep_group(pgid);
        }
        let _ = kill(pid, libc::SIGKILL);
        if !wait_for_gone(clock, pid, grace).await {
            let why = format!("pid {pid} still alive after SIGKILL");
            return (ReapOutcome::Survived, Some(why));
        }
        outcome = ReapOutcome::Killed;
    }
    if leads_group {
        sweep_group(pgid);
    }
    (outcome, None)
}

/// None once the process was asked to end.
fn terminate(fs: &Fs, entry: &Entry, leads_group: bool) -> Option<Reaped> {
    let pid = entry.pid;
    if pid <= 0 || kill(pid, 0).is_err() {
        return Some((ReapOutcome::AlreadyGone, None));
    }
    let identified = confirm_identity(fs, entry);
    if !process_alive(fs, pid) {
        if leads_group && identified.is_ok() {
            sweep_group(entry.pgid);
        }
        return Some((ReapOutcome::AlreadyGone, None));
    }
    if let Err(err) = identified {
        return Some((ReapOutcome::Unidentified, Some(err)));
    }
    match kill(pid, libc::SIGTERM) {
        Ok(()) => None,
        Err(err) if err.raw_os_error() == Some(libc::ESRCH) => {
            Some((ReapOutcome::AlreadyGone, None))
        }
        Err(err) => {
            let why = format!("SIGTERM pid {pid}: {}", os_error(&err));
            Some((ReapOutcome::Unidentified, Some(why)))
        }
    }
}

fn confirm_identity(fs: &Fs, entry: &Entry) -> Result<(), String> {
    let current = process_start_time(fs, entry.pid)?;
    let recorded = &entry.process_start_time;
    if recorded.is_empty() || current != *recorded {
        return Err(format!(
            "start time {} does not match recorded {}",
            golang::quote(&current),
            golang::quote(recorded)
        ));
    }
    Ok(())
}

pub(crate) fn kill(pid: i32, signal: i32) -> std::io::Result<()> {
    match unsafe { libc::kill(pid, signal) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

fn sweep_group(pgid: i32) {
    let _ = kill(-pgid, libc::SIGKILL);
}

/// False for a process that ended and that its parent has not collected.
pub fn process_alive(fs: &Fs, pid: i32) -> bool {
    pid > 0 && kill(pid, 0).is_ok() && !is_zombie(fs, pid)
}

async fn alive(pid: i32) -> bool {
    files::run(move |fs| process_alive(fs, pid)).await
}

#[expect(clippy::disallowed_methods, reason = "it polls a process")]
async fn wait_for_gone(clock: &Clock, pid: i32, timeout: Duration) -> bool {
    let mut deadline = clock.new_timer(GONE_DEADLINE_TIMER, timeout);
    while alive(pid).await {
        tokio::select! {
            biased;
            _ = deadline.fired() => return !alive(pid).await,
            () = tokio::time::sleep(GONE_POLL) => {}
        }
    }
    true
}

#[cfg(target_os = "linux")]
fn process_start_time(fs: &Fs, pid: i32) -> Result<String, String> {
    let fields =
        stat_fields(fs, pid).map_err(|err| format!("read start time of pid {pid}: {err}"))?;
    match fields.get(19) {
        Some(started) => Ok(started.clone()),
        None => Err(format!(
            "unparseable /proc/{pid}/stat: {} fields after comm",
            fields.len()
        )),
    }
}

#[cfg(target_os = "linux")]
fn is_zombie(fs: &Fs, pid: i32) -> bool {
    stat_fields(fs, pid).is_ok_and(|fields| fields.first().is_some_and(|state| state == "Z"))
}

/// What follows the program's name, which may itself hold spaces and brackets.
#[cfg(target_os = "linux")]
fn stat_fields(fs: &Fs, pid: i32) -> Result<Vec<String>, String> {
    let path = format!("/proc/{pid}/stat");
    let raw = fs
        .read(&path)
        .map_err(|err| PathError::new("open", &path, err).to_string())?;
    let raw = String::from_utf8_lossy(&raw);
    match raw.rfind(')') {
        Some(end) => Ok(raw[end + 1..]
            .split_whitespace()
            .map(str::to_string)
            .collect()),
        None => Err(format!("unparseable {path}")),
    }
}

#[cfg(target_os = "macos")]
fn process_start_time(_: &Fs, pid: i32) -> Result<String, String> {
    let proc = crate::darwin::kinfo(pid)
        .map_err(|err| format!("read start time of pid {pid}: {}", os_error(&err)))?;
    match proc.started() {
        (0, 0) => Err(format!("pid {pid} reports no start time")),
        (seconds, micros) => Ok(format!("{seconds}.{micros:06}")),
    }
}

#[cfg(target_os = "macos")]
fn is_zombie(_: &Fs, pid: i32) -> bool {
    crate::darwin::kinfo(pid).is_ok_and(|proc| proc.is_zombie())
}
