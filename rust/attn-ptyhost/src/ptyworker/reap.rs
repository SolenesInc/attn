use std::time::Duration;

use attn_machine::run::combined_output;
use attn_rt::files::Fs;
use attn_rt::golang::{duration_string, filepath};
use attn_rt::{CancelCtx, files};
use serde::Serialize;
use serde_json::json;
use tokio::time::timeout;

use super::{
    HelloParams, METHOD_HELLO, METHOD_REMOVE, RPC_MAJOR, RPC_MINOR, RegistryEntry,
    TEARDOWN_RPC_TIMEOUT, read_registry,
};
use crate::conn::{Conn, ConnError};
use crate::process::{alive, gone_within};
use crate::records::{ReadError, files_of_daemons, is_json};

const DIAL_TIMEOUT: Duration = Duration::from_secs(2);
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const WORKER_EXIT_GRACE: Duration = Duration::from_millis(500);
const EXIT_POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReapOutcome {
    Removed,
    AlreadyGone,
    Failed,
    Unidentified,
}

impl ReapOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ReapOutcome::Removed => "removed",
            ReapOutcome::AlreadyGone => "already gone",
            ReapOutcome::Failed => "failed",
            ReapOutcome::Unidentified => "unidentified",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReapResult {
    pub session_id: String,
    pub worker_pid: i32,
    pub outcome: ReapOutcome,
    pub err: Option<String>,
}

pub fn registry_paths(fs: &Fs, data_dir: &str) -> Vec<String> {
    files_of_daemons(
        fs,
        &filepath::join(&[data_dir, "workers"]),
        "registry",
        is_json,
    )
}

/// Every record of a terminal under the data folder, those in quarantine too.
pub fn record_paths(fs: &Fs, data_dir: &str) -> Vec<String> {
    let root = filepath::join(&[data_dir, "workers"]);
    let mut paths = registry_paths(fs, data_dir);
    let quarantined = |name: &str| name.contains(".json.");
    paths.extend(files_of_daemons(fs, &root, "quarantine", quarantined));
    paths.sort();
    paths
}

/// Ends the terminal of every record under the data folder, one after another.
pub async fn reap_data_dir(data_dir: &str) -> Vec<ReapResult> {
    let listed = data_dir.to_string();
    let paths = files::run(move |fs| record_paths(fs, &listed)).await;

    let mut results = Vec::with_capacity(paths.len());
    for path in paths {
        let registry_path = started_registry_path(&path);
        let read = path.clone();
        match files::run(move |fs| read_registry(fs, &read)).await {
            Err(err) if err.is_missing() => {}
            Err(err) => results.push(unreadable(&path, &registry_path, &err)),
            Ok(entry) => results.push(reap_entry(&entry, &registry_path).await),
        }
    }
    results
}

fn unreadable(path: &str, registry_path: &str, err: &ReadError) -> ReapResult {
    let name = filepath::base(registry_path);
    ReapResult {
        session_id: name.strip_suffix(".json").unwrap_or(name).into(),
        worker_pid: 0,
        outcome: ReapOutcome::Failed,
        err: Some(format!("unreadable registry {path}: {err}")),
    }
}

/// The path that the worker was started with, which its record no longer has once it is in quarantine.
pub fn started_registry_path(path: &str) -> String {
    let dir = filepath::dir(path);
    if filepath::base(&dir) != "quarantine" {
        return path.into();
    }
    let name = filepath::base(path);
    let name = name.split_once(".json.").map_or(name, |(name, _)| name);
    let record = format!("{name}.json");
    filepath::join(&[&filepath::dir(&dir), "registry", &record])
}

async fn reap_entry(entry: &RegistryEntry, registry_path: &str) -> ReapResult {
    let result = |(outcome, err)| ReapResult {
        session_id: entry.session_id.clone(),
        worker_pid: entry.worker_pid,
        outcome,
        err,
    };
    let pid = entry.worker_pid;
    if pid <= 0 || !alive(pid).await {
        return result(worker_gone(entry, ReapOutcome::AlreadyGone).await);
    }
    let failed = match request_worker_remove(entry).await {
        Ok(()) if gone_within(pid, TEARDOWN_RPC_TIMEOUT, EXIT_POLL).await => {
            return result(worker_gone(entry, ReapOutcome::Removed).await);
        }
        Ok(()) => "worker accepted remove but did not exit".into(),
        Err(err) => err,
    };
    if gone_within(pid, WORKER_EXIT_GRACE, EXIT_POLL).await {
        return result(worker_gone(entry, ReapOutcome::AlreadyGone).await);
    }
    let outcome = match process_has_arg(pid, registry_path).await {
        true => ReapOutcome::Failed,
        false => ReapOutcome::Unidentified,
    };
    result((outcome, Some(failed)))
}

async fn worker_gone(entry: &RegistryEntry, gone: ReapOutcome) -> (ReapOutcome, Option<String>) {
    let child = entry.child_pid;
    if child > 0 && alive(child).await {
        let why = format!("worker exited but its child pid {child} is still running");
        return (ReapOutcome::Failed, Some(why));
    }
    (gone, None)
}

#[expect(
    clippy::disallowed_methods,
    reason = "it limits an answer over a socket"
)]
async fn request_worker_remove(entry: &RegistryEntry) -> Result<(), String> {
    if entry.socket_path.trim().is_empty() {
        return Err("registry entry has no socket path".into());
    }
    let mut conn = Conn::dial_within(DIAL_TIMEOUT, &entry.socket_path).await?;
    let hello = HelloParams {
        rpc_major: RPC_MAJOR,
        rpc_minor: RPC_MINOR,
        daemon_instance_id: entry.daemon_instance_id.clone(),
        control_token: entry.control_token.clone(),
        ..HelloParams::default()
    };
    let greeting = accepted(&mut conn, "reap-hello", METHOD_HELLO, &hello);
    let greeted = timeout(HELLO_TIMEOUT, greeting).await;
    greeted.map_err(|_| "i/o timeout")??;
    let params = json!({});
    let removing = accepted(&mut conn, "reap-remove", METHOD_REMOVE, &params);
    let why = match timeout(TEARDOWN_RPC_TIMEOUT, removing).await {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(NotAccepted::Unsent(why))) => return Err(why),
        Ok(Err(NotAccepted::Answered(why))) => why,
        Err(_) => "i/o timeout".into(),
    };
    let limit = duration_string(TEARDOWN_RPC_TIMEOUT);
    Err(format!("worker removal response (timeout {limit}): {why}"))
}

enum NotAccepted {
    Unsent(String),
    Answered(String),
}

impl From<NotAccepted> for String {
    fn from(err: NotAccepted) -> String {
        match err {
            NotAccepted::Unsent(why) | NotAccepted::Answered(why) => why,
        }
    }
}

async fn accepted(
    conn: &mut Conn,
    id: &str,
    method: &str,
    params: &impl Serialize,
) -> Result<(), NotAccepted> {
    let asked = conn.ask(id, method, params).await;
    let answer = asked.map_err(|err| match err {
        ConnError::Send(_, why) => NotAccepted::Unsent(why),
        err => NotAccepted::Answered(err.to_string()),
    })?;
    match (answer.ok, answer.error) {
        (true, _) => Ok(()),
        (false, Some(err)) => {
            let why = format!("worker {}: {}", err.code, err.message);
            Err(NotAccepted::Answered(why))
        }
        (false, None) => Err(NotAccepted::Answered("worker rejected request".into())),
    }
}

/// Whether a process runs with this argument.
pub async fn process_has_arg(pid: i32, want: &str) -> bool {
    if want.is_empty() {
        return false;
    }
    let args = files::run(move |fs: &Fs| fs.read(format!("/proc/{pid}/cmdline"))).await;
    if let Ok(args) = args {
        return args
            .split(|byte| *byte == 0)
            .any(|arg| arg == want.as_bytes());
    }
    let pid = pid.to_string();
    let args = ["-o", "command=", "-p", &pid];
    let ran = combined_output(&CancelCtx::background(), "ps", &args).await;
    ran.ended.is_ok() && ran.output.contains(want)
}
