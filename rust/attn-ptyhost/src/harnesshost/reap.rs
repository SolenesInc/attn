use std::sync::Arc;

use attn_machine::procreap::{ReapOutcome, ReapResult};
use attn_rt::golang::filepath::{base, dir, join};
use attn_rt::{CancelCtx, Lifetime, files};

use super::{CALL_TIMEOUT, Config, EXIT_POLL, Error, FLAG, Hosts, hosts_dir, incarnation_of};
use crate::process::{alive, gone_within, running_with};
use crate::ptyhost::{HostRegistry, read_host_registry};
use crate::records::{files_of_daemons, is_json};

/// Shuts down every host under the data folder and its agents, one after another. A process that does not prove to be
/// the host of its record is left alone.
pub async fn reap_data_dir(data_dir: &str) -> Vec<ReapResult> {
    let root = join(&[data_dir, "harness-hosts"]);
    let paths = files::run(move |fs| files_of_daemons(fs, &root, "hosts", is_json)).await;
    let mut results = Vec::with_capacity(paths.len());
    for path in paths {
        let read = path.clone();
        let entry = files::run(move |fs| read_host_registry(fs, &read)).await;
        let (pid, (outcome, err)) = match entry {
            Err(err) => (0, (ReapOutcome::Unreadable, Some(err.to_string()))),
            Ok(entry) if entry.host_pid <= 0 => (
                0,
                (ReapOutcome::Unreadable, Some("missing host PID".into())),
            ),
            Ok(entry) if !alive(entry.host_pid).await => {
                (entry.host_pid, (ReapOutcome::AlreadyGone, None))
            }
            Ok(entry) => {
                let (outcome, err) = shut_down(data_dir, &path, &entry).await;
                (entry.host_pid, (outcome, err.map(|err| err.to_string())))
            }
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

async fn shut_down(
    data_dir: &str,
    path: &str,
    entry: &HostRegistry,
) -> (ReapOutcome, Option<Error>) {
    let cfg = Config {
        data_root: data_dir.into(),
        daemon_instance_id: entry.daemon_instance_id.clone(),
    };
    if dir(path) != hosts_dir(&cfg.root()) {
        let why = "harness host registry is outside its daemon's folder";
        return (ReapOutcome::Unidentified, Some(why.to_string().into()));
    }
    let starts_none = || Box::pin(async { Err("the reaping starts no host".to_string()) }) as _;
    let hosts = Hosts::new(cfg, Arc::new(starts_none), Lifetime::new());
    let background = CancelCtx::background();
    let (ctx, _limit) = background.with_timeout(CALL_TIMEOUT);
    let asked = async {
        let host = hosts.find(incarnation_of(path)).await?;
        host.info(&ctx).await?;
        host.shutdown(&ctx).await
    };
    let asked = asked.await;
    let gone = || gone_within(entry.host_pid, CALL_TIMEOUT, EXIT_POLL);
    match asked {
        Ok(()) if gone().await => (ReapOutcome::Terminated, None),
        Ok(()) => {
            let why = "harness host accepted shutdown but did not exit";
            (ReapOutcome::Survived, Some(why.to_string().into()))
        }
        Err(Error::Gone) if gone().await => (ReapOutcome::AlreadyGone, None),
        Err(err) => (ReapOutcome::Unidentified, Some(err)),
    }
}

pub async fn running_host_pids(data_dir: &str) -> Result<Vec<i32>, String> {
    let hosts = join(&[data_dir, "harness-hosts"]);
    running_with(&[FLAG, &format!("--host-registry-path {hosts}/")]).await
}
