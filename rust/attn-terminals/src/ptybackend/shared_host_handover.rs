use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use attn_foundation::{buildinfo, crashpoint};
use attn_ptyhost::ptyhost::{
    self, Artifact, HandoverParams, HandoverResult, HostInfoResult, HostRegistry,
};
use attn_ptyhost::ptyworker;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, files};
use parking_lot::Mutex;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::link::{DEFAULT_RPC_TIMEOUT, Nothing};
use super::shared_host::Incarnation;
use super::shared_host_artifacts::{PROBE_COLS, PROBE_PREFIX, PROBE_ROWS};
use super::worker::{Session, WorkerBackend, decode_shared, json_files, pid_alive};
use super::{AttachOptions, Error, Kind};

const REHEARSAL: &str = "handover-rehearsal";
const NO_REPLAY: AttachOptions = AttachOptions { omit_replay: true };

#[derive(Default)]
pub(super) struct Handover {
    done: CancellationToken,
    outcome: OnceLock<Result<(), Error>>,
}

pub(super) type Handovers = Mutex<HashMap<Incarnation, Arc<Handover>>>;

/// Lets the ones who wait go on, however the handover ends.
struct Running<'a> {
    all: &'a Handovers,
    host: &'a Incarnation,
    handover: Arc<Handover>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.all.lock().remove(self.host);
        self.handover.done.cancel();
    }
}

impl WorkerBackend {
    pub(super) fn is_handing_over(&self) -> bool {
        !self.handovers.lock().is_empty()
    }

    /// Replaces the host of a terminal by this daemon's build of it. The terminals run on. Await it to its end: a caller that
    /// leaves midway leaves the host of the rehearsal running.
    pub async fn upgrade_worker(self: &Arc<Self>, ctx: &CancelCtx, id: &str) -> Result<(), Error> {
        let session = self.session(id).await?;
        self.hand_over(ctx, &Incarnation::of(&session)).await?;
        let greeted = self.connect(ctx, &session).await.map(drop);
        greeted.map_err(|err| err.within("re-handshake after handover"))
    }

    /// Terminals of one host that ask at the same time share one handover.
    async fn hand_over(self: &Arc<Self>, ctx: &CancelCtx, host: &Incarnation) -> Result<(), Error> {
        let (handover, joined) = {
            let mut handovers = self.handovers.lock();
            match handovers.get(host) {
                Some(running) => (running.clone(), true),
                None => {
                    let handover = Arc::new(Handover::default());
                    handovers.insert(host.clone(), handover.clone());
                    (handover, false)
                }
            }
        };
        if joined {
            ctx.wait(handover.done.cancelled()).await?;
            let outcome = handover.outcome.get().cloned();
            return outcome.unwrap_or_else(|| Err(Error::new("the handover was given up")));
        }
        let running = Running {
            all: &self.handovers,
            host,
            handover,
        };
        let outcome = self.run_handover(ctx, host).await;
        let _ = running.handover.outcome.set(outcome.clone());
        outcome
    }

    #[expect(clippy::disallowed_methods, reason = "it times a process, for the log")]
    async fn run_handover(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &Incarnation,
    ) -> Result<(), Error> {
        let ours = &buildinfo::get().snapshot_format;
        let before = self.host_info(ctx, host).await?;
        let served = &before.snapshot_format;
        if served == ours {
            return Ok(());
        }
        if !can_hand_over(&before) {
            let why = format!("it serves terminal format {served}, this daemon reads {ours}");
            return Err(Error::says(Kind::HandoverUnsupported, &why));
        }
        self.validate_shared_candidate(ctx, false).await?;
        let target = self.launch_artifact_now().await?;
        let (_, entry) = self.registry_of(host).await?;
        let running = entry.artifact_id;
        if running == target.id {
            return Err(Error::new(format!(
                "shared PTY host already runs {}, the newest build that passed its check, and that build serves terminal format {served}, not this daemon's {ours}",
                target.id
            )));
        }
        let (dir, id) = (self.artifacts_dir().to_string(), running.clone());
        let stored = files::run(move |fs| ptyhost::stored_artifact(fs, &dir, &id)).await;
        let current = stored.ok_or_else(|| {
            Error::new(format!(
                "the build the shared PTY host runs ({running}) is no longer stored, so its handover to {} cannot be rehearsed",
                target.id
            ))
        })?;
        let rehearsed = Instant::now();
        self.rehearse_handover(ctx, &current, &target)
            .await
            .map_err(|err| {
                err.within(&format!(
                    "rehearse handover {} -> {}",
                    current.id, target.id
                ))
            })?;
        let started = Instant::now();
        crashpoint::at("shared-handover-before-request").await;
        let handed_over = self.request_handover(ctx, host, &target).await;
        self.close_control(host).await;
        let handed_over = handed_over?;
        crashpoint::at("shared-handover-after-request").await;
        let socket = &host.socket_path;
        let after = self.host_info(ctx, host).await.map_err(|err| {
            err.within(&format!(
                "shared PTY host at {socket} did not answer after handing over to {}",
                target.id
            ))
        })?;
        if after.host_pid != before.host_pid || after.snapshot_format != *ours {
            return Err(Error::new(format!(
                "handover to {} did not take effect: host pid {} -> {}, terminal format {served} -> {}",
                target.id, before.host_pid, after.host_pid, after.snapshot_format
            )));
        }
        self.logf(format!(
            "shared PTY host handed over: socket={socket} pid={} terminals={} {} -> {} rehearsal={} handover={}",
            after.host_pid,
            handed_over.terminals,
            current.id,
            target.id,
            WorkerBackend::rounded(started - rehearsed),
            WorkerBackend::rounded(started.elapsed()),
        ));
        Ok(())
    }

    async fn request_handover(
        &self,
        ctx: &CancelCtx,
        host: &Incarnation,
        target: &Artifact,
    ) -> Result<HandoverResult, Error> {
        let params = HandoverParams {
            executable: target.path.clone(),
            generation: target.id.clone(),
        };
        let method = ptyhost::METHOD_HANDOVER;
        let answer = self.call(ctx, &host.endpoint(), method, &params).await;
        answer
            .and_then(|answer| decode_shared(&answer, method))
            .map_err(|err| {
                err.within(&format!(
                    "hand over shared PTY host at {} to {}",
                    host.socket_path, target.id
                ))
            })
    }

    async fn registry_of(
        self: &Arc<Self>,
        host: &Incarnation,
    ) -> Result<(String, HostRegistry), Error> {
        let (backend, wanted) = (self.clone(), host.clone());
        let found = files::run(move |fs| {
            let mut hosts = backend.host_registries(fs).into_iter();
            hosts.find(|(_, entry)| Incarnation::of_host(entry) == wanted)
        });
        found.await.ok_or_else(|| {
            let socket = &host.socket_path;
            Error::new(format!(
                "no host registry entry names the shared PTY host at {socket}"
            ))
        })
    }

    /// Does the whole handover once on a host of its own, with a probe in place of the user's terminals.
    async fn rehearse_handover(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        from: &Artifact,
        to: &Artifact,
    ) -> Result<(), Error> {
        let _host = self.host.lock().await;
        let host = self.start_shared_host(ctx, from).await?;
        let rehearsed = self.rehearse_on(ctx, &host, from, to).await;
        self.stop_rehearsal_host(ctx, host).await;
        rehearsed
    }

    async fn stop_rehearsal_host(self: &Arc<Self>, ctx: &CancelCtx, host: HostRegistry) {
        let inc = Incarnation::of_host(&host);
        let (ctx, _limit) = ctx.without_cancel().with_timeout(DEFAULT_RPC_TIMEOUT);
        let method = ptyhost::METHOD_SHUTDOWN;
        if let Err(err) = self.call(&ctx, &inc.endpoint(), method, &Nothing {}).await {
            self.logf(format!(
                "stop the shared PTY host that rehearsed a handover at {}: {err}",
                inc.socket_path
            ));
        }
        self.release_incarnation_if_unused(&inc).await;
        if !pid_alive(host.host_pid) {
            self.forget_dead_rehearsal_host(host).await;
        }
    }

    async fn rehearse_on(
        &self,
        ctx: &CancelCtx,
        host: &HostRegistry,
        from: &Artifact,
        to: &Artifact,
    ) -> Result<(), Error> {
        let inc = Incarnation::of_host(host);
        let probe = self.spawn_committed_probe(ctx, host, from).await?;
        let asked = self
            .ask_probe(ctx, &probe, REHEARSAL, NO_REPLAY, 80, 24)
            .await;
        let before = asked.map_err(|err| err.within("before the handover"))?;
        self.request_handover(ctx, &inc, to).await?;
        self.close_control(&inc).await;
        let info = self.host_info(ctx, &inc).await;
        let info =
            info.map_err(|err| err.within("rehearsal host did not answer after the handover"))?;
        let ours = &buildinfo::get().snapshot_format;
        if info.host_pid != host.host_pid || info.snapshot_format != *ours {
            return Err(Error::new(format!(
                "rehearsal host came back as pid {} with terminal format {}, want pid {} with {ours}",
                info.host_pid, info.snapshot_format, host.host_pid
            )));
        }
        let screen = self.snapshot_of(ctx, &probe).await;
        let screen =
            screen.map_err(|err| err.within("read the probe screen after the handover"))?;
        if !screen.screen_text.unwrap_or_default().contains(&before) {
            let before = quote(&before);
            return Err(Error::new(format!(
                "the probe screen lost {before} across the handover"
            )));
        }
        let asked = self.ask_probe(ctx, &probe, REHEARSAL, NO_REPLAY, PROBE_COLS, PROBE_ROWS);
        let asked = asked.await.map(drop);
        asked.map_err(|err| err.within("after the handover"))
    }

    async fn spawn_committed_probe(
        &self,
        ctx: &CancelCtx,
        host: &HostRegistry,
        artifact: &Artifact,
    ) -> Result<Session, Error> {
        let (probe, _owner) = self.spawn_probe(ctx, host, artifact).await?;
        let inc = Incarnation::of_host(host);
        let committed = self.commit_session(ctx, &inc, &probe.id).await;
        committed.map_err(|err| err.within("commit probe"))?;
        Ok(probe)
    }

    async fn forget_dead_rehearsal_host(self: &Arc<Self>, host: HostRegistry) {
        let backend = self.clone();
        files::run(move |fs| {
            for (path, entry) in backend.host_registries(fs) {
                if entry.host_pid == host.host_pid && entry.control_token == host.control_token {
                    let _ = fs.remove_file(path);
                }
            }
            let _ = fs.remove_file(&host.socket_path);
            for path in json_files(fs, &backend.registry_dir(), PROBE_PREFIX) {
                let entry = ptyworker::read_registry(fs, &path);
                if entry.is_ok_and(|entry| entry.worker_pid == host.host_pid) {
                    let _ = fs.remove_file(path);
                }
            }
        })
        .await;
    }
}

fn can_hand_over(host: &HostInfoResult) -> bool {
    let capability = ptyhost::CAPABILITY_HANDOVER;
    host.capabilities.iter().any(|has| has == capability)
}
