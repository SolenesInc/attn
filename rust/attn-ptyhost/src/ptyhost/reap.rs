use std::time::Duration;

use attn_machine::procreap::{ReapOutcome, ReapResult};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, clean, dir, join};
use serde_json::value::RawValue;

use super::{
    HostInfoResult, HostRegistry, METHOD_HOST_INFO, METHOD_SHUTDOWN, host_registry_dir,
    read_host_registry, validate_socket_path,
};
use crate::conn::{Conn, ConnError};
use crate::process::{alive, gone_within, running_with};
use crate::ptyworker::{HelloParams, METHOD_HELLO, RPC_MAJOR, RPC_MINOR};
use crate::records::{files_of_daemons, is_json};

const DIAL_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_POLL: Duration = Duration::from_millis(20);

pub fn host_registry_paths(fs: &Fs, data_dir: &str) -> Vec<String> {
    files_of_daemons(fs, &join(&[data_dir, "pty-hosts"]), "hosts", is_json)
}

/// Shuts down every terminal host under the data folder, one after another. A process that does not prove to be the host
/// of its record is left alone.
pub async fn reap_data_dir(data_dir: &str) -> Vec<ReapResult> {
    let listed = data_dir.to_string();
    let paths = files::run(move |fs| host_registry_paths(fs, &listed)).await;
    let mut results = Vec::with_capacity(paths.len());
    for path in paths {
        let read = path.clone();
        let entry = files::run(move |fs| read_host_registry(fs, &read)).await;
        let (pid, (outcome, err)) = match entry {
            Err(err) => (0, (ReapOutcome::Unreadable, Some(err.to_string()))),
            Ok(entry) => (entry.host_pid, reap(data_dir, &path, &entry).await),
        };
        results.push(ReapResult {
            id: base(&path).into(),
            pid,
            outcome,
            path,
            err,
        });
    }
    results
}

async fn reap(data_dir: &str, path: &str, entry: &HostRegistry) -> (ReapOutcome, Option<String>) {
    let pid = entry.host_pid;
    if pid <= 0 {
        return (ReapOutcome::Unreadable, Some("missing host PID".into()));
    }
    if !alive(pid).await {
        return (ReapOutcome::AlreadyGone, None);
    }
    let gone = || gone_within(pid, EXIT_TIMEOUT, EXIT_POLL);
    match shut_down(data_dir, path, entry).await {
        Ok(()) if gone().await => (ReapOutcome::Terminated, None),
        Ok(()) => {
            let why = "host accepted shutdown but did not exit";
            (ReapOutcome::Survived, Some(why.into()))
        }
        Err(NotShutDown::Broken(_)) if gone().await => (ReapOutcome::AlreadyGone, None),
        Err(NotShutDown::Broken(why) | NotShutDown::Refused(why)) => {
            (ReapOutcome::Unidentified, Some(why))
        }
    }
}

enum NotShutDown {
    Broken(String),
    Refused(String),
}

impl From<ConnError> for NotShutDown {
    fn from(err: ConnError) -> NotShutDown {
        match err {
            ConnError::Unreadable(why) => NotShutDown::Refused(why),
            err => NotShutDown::Broken(err.to_string()),
        }
    }
}

impl From<String> for NotShutDown {
    fn from(why: String) -> NotShutDown {
        NotShutDown::Refused(why)
    }
}

pub async fn running_host_pids(data_dir: &str) -> Result<Vec<i32>, String> {
    running_with(&[&marker(data_dir)]).await
}

fn marker(data_dir: &str) -> String {
    let hosts = join(&[data_dir, "pty-hosts"]);
    format!("--host-registry-path {hosts}/")
}

async fn shut_down(data_dir: &str, path: &str, entry: &HostRegistry) -> Result<(), NotShutDown> {
    let daemon = &entry.daemon_instance_id;
    if daemon.is_empty()
        || entry.control_token.is_empty()
        || dir(&clean(path)) != host_registry_dir(data_dir, daemon)
    {
        return Err("invalid host registry identity".to_string().into());
    }
    validate_socket_path(data_dir, daemon, &entry.socket_path)?;
    let mut conn = Conn::dial_within(DIAL_TIMEOUT, &entry.socket_path).await?;
    let shutting_down = async {
        let hello = HelloParams {
            rpc_major: RPC_MAJOR,
            rpc_minor: RPC_MINOR,
            daemon_instance_id: daemon.clone(),
            control_token: entry.control_token.clone(),
            ..HelloParams::default()
        };
        call(&mut conn, METHOD_HELLO, Some(&hello)).await?;
        let info = call(&mut conn, METHOD_HOST_INFO, None).await?;
        let info = info.as_deref().map_or("", RawValue::get);
        let info: HostInfoResult = serde_json::from_str(info).map_err(|err| err.to_string())?;
        if info.host_pid != entry.host_pid {
            return Err("host PID does not match its registry".to_string().into());
        }
        call(&mut conn, METHOD_SHUTDOWN, None).await.map(drop)
    };
    let shut_down = attn_rt::realtime::io_timeout(SHUTDOWN_TIMEOUT, shutting_down).await;
    shut_down.unwrap_or_else(|_| Err("i/o timeout".to_string().into()))
}

async fn call(
    conn: &mut Conn,
    method: &str,
    params: Option<&HelloParams>,
) -> Result<Option<Box<RawValue>>, NotShutDown> {
    let answer = conn.ask(&format!("reap-{method}"), method, &params).await?;
    if answer.ok {
        return Ok(answer.result);
    }
    let why = answer.error.map_or("<nil>".into(), |err| {
        format!("&{{Code:{} Message:{}}}", err.code, err.message)
    });
    Err(format!("host {method} rejected: {why}").into())
}

#[cfg(test)]
mod tests {
    use super::marker;
    use crate::process::pids_with;

    #[test]
    fn only_the_hosts_of_the_folder_are_its_own() {
        let table = "  10 /opt/attn-pty-host --host-registry-path /data/pty-hosts/d/hosts/a.json
             11 /opt/attn-pty-host --host-registry-path /data-2/pty-hosts/d/hosts/a.json
             12 grep pty-hosts
             13 /opt/attn-pty-host --socket-path x --host-registry-path /data/pty-hosts/e/hosts/b.json --y
        ";
        assert_eq!(pids_with(table, &[&marker("/data/")]), [10, 13]);
    }
}
