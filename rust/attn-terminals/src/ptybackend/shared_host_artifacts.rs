use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::buildinfo;
use attn_foundation::launchcontract::PreparedLaunchAttempt;
use attn_machine::{GO_ARCH, GO_OS};
use attn_ptyhost::conn::{Conn, Incoming};
use attn_ptyhost::ptyhost::{
    self, Artifact, ArtifactEnvironment, ArtifactReceipt, HostInfoResult, HostRegistry,
    KeptArtifact, SpawnParams,
};
use attn_ptyhost::ptyworker::{self, ResizeParams};
use attn_rt::files::{self, Fs};
use attn_rt::golang::{duration_string, quote};
use attn_rt::{CancelCtx, pausepoint, random};
use parking_lot::Mutex;
use tokio::sync::{RwLock, mpsc};
use tokio::time::Instant;

use super::error::is_retiring_shared_host;
use super::link::{DEFAULT_RPC_TIMEOUT, Frame, Nothing, next_frame};
use super::shared_host::Incarnation;
use super::worker::{Pids, Session, WorkerBackend, pid_alive};
use super::{AttachOptions, Error, Kind, OutputEvent, WorkerBackendConfig};

const PROBE_CONTRACT: i32 = 1;
pub(super) const PROBE_COLS: u16 = 97;
pub(super) const PROBE_ROWS: u16 = 31;
pub(super) const PROBE_PREFIX: &str = "probe-";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedArtifactRejection {
    pub artifact_id: String,
    pub source: String,
    pub reason: String,
    /// The build that terminals start on instead, empty when there is none.
    pub fallback_id: String,
}

/// The build that this daemon came with.
struct Candidate {
    source: String,
    id: Result<String, String>,
}

#[derive(Default)]
struct Verdict {
    pinned: Option<Artifact>,
    /// Why the candidate was rejected in this run of the daemon.
    rejected: Option<String>,
}

pub(super) struct Artifacts {
    dir: String,
    candidate: Candidate,
    verdict: Mutex<Verdict>,
    checking: tokio::sync::Mutex<()>,
    /// Read while a harness host starts on a build, written while builds are removed.
    launching: Arc<RwLock<()>>,
}

impl Artifacts {
    pub fn load(fs: &Fs, cfg: &WorkerBackendConfig) -> Artifacts {
        let dir = ptyhost::artifacts_dir(&cfg.data_root, &cfg.daemon_instance_id);
        let id = ptyhost::hash_artifact(fs, &cfg.binary_path);
        let candidate = id.as_ref().ok().and_then(|id| passed(fs, &dir, id));
        let pinned = candidate.or_else(|| last_known_good(fs, &dir));
        Artifacts {
            dir,
            candidate: Candidate {
                source: cfg.binary_path.clone(),
                id,
            },
            verdict: Mutex::new(Verdict {
                pinned,
                rejected: None,
            }),
            checking: tokio::sync::Mutex::default(),
            launching: Arc::default(),
        }
    }

    fn pinned_id(&self) -> String {
        let verdict = self.verdict.lock();
        verdict.pinned.clone().unwrap_or_default().id
    }
}

fn environment() -> ArtifactEnvironment {
    ArtifactEnvironment {
        os: GO_OS.into(),
        arch: GO_ARCH.into(),
        core_protocol: ptyworker::RPC_MAJOR,
        snapshot_format: buildinfo::get().snapshot_format.clone(),
        probe_contract: PROBE_CONTRACT,
    }
}

fn receipt_here(fs: &Fs, dir: &str, id: &str) -> Option<ArtifactReceipt> {
    let receipt = ptyhost::read_artifact_receipt(fs, dir, id).ok()?;
    (receipt.environment == environment()).then_some(receipt)
}

pub(super) fn passed(fs: &Fs, dir: &str, id: &str) -> Option<Artifact> {
    receipt_here(fs, dir, id).filter(|receipt| receipt.passed)?;
    ptyhost::stored_artifact(fs, dir, id)
}

fn last_known_good(fs: &Fs, dir: &str) -> Option<Artifact> {
    let mut latest: Option<(SystemTime, Artifact)> = None;
    for id in ptyhost::stored_artifact_ids(fs, dir) {
        let Some(receipt) = receipt_here(fs, dir, &id).filter(|receipt| receipt.passed) else {
            continue;
        };
        let Some(artifact) = ptyhost::stored_artifact(fs, dir, &id) else {
            continue;
        };
        if latest
            .as_ref()
            .is_none_or(|(at, _)| receipt.checked_at > *at)
        {
            latest = Some((receipt.checked_at, artifact));
        }
    }
    latest.map(|(_, artifact)| artifact)
}

fn rounded(took: Duration) -> String {
    let millis = (took + Duration::from_micros(500)).as_millis();
    duration_string(Duration::from_millis(millis as u64))
}

impl WorkerBackend {
    async fn candidate_rejection(&self, id: &str) -> Option<String> {
        if let Some(why) = self.artifacts.verdict.lock().rejected.clone() {
            return Some(why);
        }
        let (dir, id) = (self.artifacts.dir.clone(), id.to_string());
        let receipt = files::run(move |fs| receipt_here(fs, &dir, &id)).await;
        receipt
            .filter(|receipt| !receipt.passed)
            .map(|receipt| receipt.reason)
    }

    pub fn shared_artifact_ready(&self) -> bool {
        self.artifacts.verdict.lock().pinned.is_some()
    }

    /// Why the build that this daemon came with cannot be read.
    pub fn shared_candidate_error(&self) -> Option<&str> {
        self.artifacts
            .candidate
            .id
            .as_ref()
            .err()
            .map(String::as_str)
    }

    pub(super) async fn launch_artifact_now(&self) -> Result<Artifact, Error> {
        let pinned = self.artifacts.verdict.lock().pinned.clone();
        if let Some(pinned) = pinned {
            return Ok(pinned);
        }
        let id = self.artifacts.candidate.id.clone().unwrap_or_default();
        Err(match self.candidate_rejection(&id).await {
            Some(why) => Error::new(format!("shared PTY host {id} was rejected: {why}")),
            None => Error::new(format!("shared PTY host {id} has not passed its check")),
        })
    }

    /// The build that a harness host starts on now.
    pub async fn launch_artifact(self: &Arc<Self>, ctx: &CancelCtx) -> Result<KeptArtifact, Error> {
        self.require_launchable_host(ctx).await?;
        let kept = Box::new(self.artifacts.launching.clone().read_owned().await);
        let artifact = self.launch_artifact_now().await?;
        Ok(KeptArtifact { artifact, kept })
    }

    /// Checks the build that this daemon came with, unless it was checked before. An explicit check gives a rejected build
    /// another try.
    pub async fn validate_shared_candidate(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        explicit: bool,
    ) -> Result<(), Error> {
        let _checking = self.artifacts.checking.lock().await;
        let id = self.artifacts.candidate.id.clone().map_err(Error::new)?;
        let checked = self.check_candidate(ctx, &id, explicit).await;
        self.collect_artifacts(id).await;
        pausepoint::at("pty-host-artifacts-collected").await;
        checked
    }

    async fn check_candidate(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        explicit: bool,
    ) -> Result<(), Error> {
        if !explicit && let Some(why) = self.candidate_rejection(id).await {
            self.report_rejection(&why).await;
            return Err(Error::new(format!(
                "shared PTY host {id} was rejected: {why}"
            )));
        }
        let (dir, source) = (
            self.artifacts.dir.clone(),
            self.artifacts.candidate.source.clone(),
        );
        let wanted = id.to_string();
        let imported = files::run(move |fs| {
            let imported = ptyhost::import_artifact(fs, &dir, &source, &wanted);
            let artifact = imported
                .map_err(|err| Error::new(format!("pin shared PTY host {source}: {err}")))?;
            let known_good = passed(fs, &dir, &artifact.id).is_some();
            Ok::<_, Error>((artifact, known_good))
        });
        let (artifact, known_good) = imported.await?;
        if known_good {
            self.promote_artifact(artifact).await;
            return Ok(());
        }

        #[expect(clippy::disallowed_methods, reason = "it times a process, for the log")]
        let started = Instant::now();
        match self.probe_artifact(ctx, &artifact).await {
            Err(err) if err.is(Kind::ArtifactRejected) => {
                return Err(self.reject_artifact(&artifact, err).await);
            }
            Err(err) => {
                return Err(err.within(&format!("shared PTY host {id} could not be checked")));
            }
            Ok(()) => {}
        }
        self.record_artifact(&artifact, None).await?;
        self.logf(format!(
            "shared PTY host artifact {id} passed validation in {}",
            rounded(started.elapsed())
        ));
        self.promote_artifact(artifact).await;
        Ok(())
    }

    async fn promote_artifact(&self, artifact: Artifact) {
        let id = artifact.id.clone();
        let previous = {
            let mut verdict = self.artifacts.verdict.lock();
            verdict.rejected = None;
            verdict.pinned.replace(artifact).unwrap_or_default().id
        };
        if previous != id {
            let previous = quote(&previous);
            self.logf(format!(
                "shared PTY host artifact promoted: {id} (previous {previous})"
            ));
            pausepoint::at("pty-host-promoted").await;
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it is when a real program was tried, read by later processes"
    )]
    async fn record_artifact(
        &self,
        artifact: &Artifact,
        rejected: Option<&Error>,
    ) -> Result<(), Error> {
        let receipt = ArtifactReceipt {
            environment: environment(),
            passed: rejected.is_none(),
            reason: rejected.map(Error::to_string).unwrap_or_default(),
            checked_at: SystemTime::now(),
        };
        let (dir, id) = (self.artifacts.dir.clone(), artifact.id.clone());
        let written =
            files::run(move |fs| ptyhost::write_artifact_receipt(fs, &dir, &id, &receipt));
        let written = written.await;
        written.map_err(|err| Error::new(format!("record shared PTY host validation: {err}")))
    }

    async fn reject_artifact(&self, artifact: &Artifact, why: Error) -> Error {
        let (id, reason) = (&artifact.id, why.to_string());
        {
            let mut verdict = self.artifacts.verdict.lock();
            verdict.rejected = Some(reason.clone());
            if verdict
                .pinned
                .as_ref()
                .is_some_and(|pinned| pinned.id == *id)
            {
                verdict.pinned = None;
            }
        }
        if let Err(err) = self.record_artifact(artifact, Some(&why)).await {
            self.logf(format!("shared PTY host artifact {id} rejected but not recorded; it is checked again next start: {err}"));
        }
        self.report_rejection(&reason).await;
        why.within(&format!("shared PTY host {id} failed validation"))
    }

    async fn report_rejection(&self, reason: &str) {
        let id = self.artifacts.candidate.id.clone().unwrap_or_default();
        let fallback_id = self.artifacts.pinned_id();
        self.logf(format!(
            "shared PTY host artifact {id} rejected: {reason} (fallback {})",
            quote(&fallback_id)
        ));
        let Some(hooks) = self.hooks() else { return };
        let told = hooks.on_shared_artifact_rejected(SharedArtifactRejection {
            artifact_id: id.clone(),
            source: self.artifacts.candidate.source.clone(),
            reason: reason.into(),
            fallback_id,
        });
        if let Err(err) = told.await {
            self.logf(format!("report rejected shared PTY host {id}: {err}"));
        }
    }

    /// Removes the stored builds that nothing runs or falls back to. A handover may be about to need one.
    async fn collect_artifacts(self: &Arc<Self>, candidate: String) {
        if self.is_handing_over() {
            return;
        }
        let _launching = self.artifacts.launching.write().await;
        let _host = self.host.lock().await;
        let backend = self.clone();
        files::run(move |fs| {
            let artifacts = &backend.artifacts;
            let mut keep = HashSet::from([candidate, artifacts.pinned_id()]);
            keep.extend(last_known_good(fs, &artifacts.dir).map(|artifact| artifact.id));
            for path in ptyhost::host_registry_paths(fs, &backend.cfg.data_root) {
                let host = ptyhost::read_host_registry(fs, &path).ok();
                let running = host.filter(|host| pid_alive(host.host_pid));
                keep.extend(running.map(|host| host.artifact_id));
            }
            for id in ptyhost::stored_artifact_ids(fs, &artifacts.dir) {
                if keep.contains(&id) {
                    continue;
                }
                if let Err(err) = ptyhost::remove_artifact(fs, &artifacts.dir, &id) {
                    backend.logf(format!(
                        "remove retired shared PTY host artifact {id}: {err}"
                    ));
                }
            }
        })
        .await;
    }

    async fn probe_artifact(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: &Artifact,
    ) -> Result<(), Error> {
        let mut retried = false;
        loop {
            let probed = match self.ensure_shared_host(ctx, Some(artifact)).await {
                Ok(host) => self.round_trip_probe(ctx, artifact, &host).await,
                Err(err) => Err(err),
            };
            let Err(err) = probed else { return Ok(()) };
            if let Some(why) = ctx.err() {
                return Err(Error::from(why).within(&err.to_string()));
            }
            if self.tasks.ended() {
                return Err(Error::of(Kind::Canceled).within(&err.to_string()));
            }
            if !retried && is_retiring_shared_host(&err) {
                retried = true;
                continue;
            }
            let unlaunched = [Kind::HostNotLaunched, Kind::HostNotReady, Kind::HostRetired];
            return Err(match unlaunched.iter().any(|kind| err.is(*kind)) {
                true => err,
                false => err.and_so(Kind::ArtifactRejected),
            });
        }
    }

    async fn round_trip_probe(
        &self,
        ctx: &CancelCtx,
        artifact: &Artifact,
        host: &HostRegistry,
    ) -> Result<(), Error> {
        let inc = Incarnation::of_host(host);
        let info = self.host_info(ctx, &inc).await?;
        let probes = |capability: &String| capability == ptyhost::CAPABILITY_PROBE_CHILD;
        if !info.capabilities.iter().any(probes) {
            self.stop_unused_rejected_host(artifact, &inc, &info).await;
            return Err(Error::new("host does not provide the validation probe"));
        }
        let (probe, _owner) = self.spawn_probe(ctx, host, artifact).await?;
        let opts = AttachOptions::default();
        let asked = self.ask_probe(ctx, &probe, "artifact-probe", opts, PROBE_COLS, PROBE_ROWS);
        let asked = asked.await.map(drop);
        self.release_incarnation_if_unused(&inc).await;
        asked
    }

    /// Sends the probe a line and returns the answer that its screen then showed.
    pub(super) async fn ask_probe(
        &self,
        ctx: &CancelCtx,
        probe: &Session,
        subscriber_id: &str,
        opts: AttachOptions,
        cols: u16,
        rows: u16,
    ) -> Result<String, Error> {
        let nonce = random::hex(8);
        let watching = self.watch_probe(ctx, probe).await;
        let mut watch = watching.map_err(|err| err.within("watch probe"))?;
        let attached = self.attach_session(ctx, probe, subscriber_id, opts).await;
        let (info, stream, mut events) = attached.map_err(|err| err.within("attach probe"))?;
        if !info.running {
            return Err(Error::new("probe child exited before answering"));
        }
        let size = ResizeParams {
            cols,
            rows,
            ..ResizeParams::default()
        };
        let resized = self.resize_session(ctx, probe, size).await;
        resized.map_err(|err| err.within("resize probe"))?;
        let line = format!("{nonce}\r");
        let sent = self.input_session(ctx, probe, line.as_bytes()).await;
        sent.map_err(|err| err.within("send probe input"))?;
        let answer = format!("ATTN-PROBE {nonce} {cols}x{rows}");
        await_probe_output(ctx, &mut events, &mut watch.from, &answer).await?;
        stream.close().await;
        Ok(answer)
    }

    /// Returns the probe and the connection that owns it: until a commit, the probe ends when that is dropped.
    pub(super) async fn spawn_probe(
        &self,
        ctx: &CancelCtx,
        host: &HostRegistry,
        artifact: &Artifact,
    ) -> Result<(Session, Conn), Error> {
        let probe = Session {
            id: format!("{PROBE_PREFIX}{}", random::hex(6)),
            socket_path: host.socket_path.clone(),
            control_token: host.control_token.clone(),
            pids: Mutex::new(Pids {
                worker: host.host_pid,
                child: 0,
            }),
            ..Session::default()
        };
        let workdir = files::temp_dir().to_string_lossy().into_owned();
        let params = SpawnParams {
            session_id: probe.id.clone(),
            agent: "probe".into(),
            cwd: workdir.clone(),
            cols: 80,
            rows: 24,
            attempts: vec![PreparedLaunchAttempt {
                executable: artifact.path.clone(),
                args: vec![artifact.path.clone(), ptyhost::PROBE_CHILD_FLAG.into()],
                env: vec!["TERM=xterm-256color".into()],
                cwd: workdir,
                ..PreparedLaunchAttempt::default()
            }],
            ..SpawnParams::default()
        };
        let endpoint = Incarnation::of_host(host).endpoint();
        let spawned = self.open_call(ctx, &endpoint, ptyhost::METHOD_SPAWN, &params);
        let (owner, _) = spawned.await.map_err(|err| err.within("spawn probe"))?;
        Ok((probe, owner))
    }

    async fn watch_probe(&self, ctx: &CancelCtx, probe: &Session) -> Result<Conn, Error> {
        let method = ptyworker::METHOD_WATCH;
        let (conn, _) = self.open_call(ctx, probe, method, &Nothing {}).await?;
        Ok(conn)
    }

    async fn stop_unused_rejected_host(
        &self,
        artifact: &Artifact,
        host: &Incarnation,
        info: &HostInfoResult,
    ) {
        if self.artifacts.pinned_id() == artifact.id || !info.session_ids.is_empty() {
            return;
        }
        let (ctx, _limit) = CancelCtx::background().with_timeout(DEFAULT_RPC_TIMEOUT);
        let method = ptyhost::METHOD_SHUTDOWN;
        if let Err(err) = self.call(&ctx, &host.endpoint(), method, &Nothing {}).await {
            self.logf(format!(
                "stop rejected shared PTY host at {}: {err}",
                host.socket_path
            ));
        }
    }

    pub(super) fn artifacts_dir(&self) -> &str {
        &self.artifacts.dir
    }

    pub(super) fn rounded(took: Duration) -> String {
        rounded(took)
    }
}

async fn probe_exit(watch: &mut Incoming) {
    loop {
        match next_frame(watch).await {
            Err(_) => return,
            Ok(Frame::Event(event)) if event.event == ptyworker::EVENT_EXIT => return,
            Ok(_) => {}
        }
    }
}

/// What the probe wrote is read before its exit is: a probe that answers and ends has answered.
async fn await_probe_output(
    ctx: &CancelCtx,
    events: &mut mpsc::Receiver<OutputEvent>,
    watch: &mut Incoming,
    want: &str,
) -> Result<(), Error> {
    let mut output = Vec::new();
    let mut exited = std::pin::pin!(probe_exit(watch));
    let shown = |output: &[u8]| {
        const TAIL: usize = 160;
        let tail = &output[output.len().saturating_sub(TAIL)..];
        format!("{} (output {})", quote(want), golang_quoted(tail))
    };
    loop {
        tokio::select! {
            biased;
            event = events.recv() => match event {
                None => return Err(Error::new(format!("probe output ended before {}", shown(&output)))),
                Some(OutputEvent::Output { data, .. }) => {
                    output.extend(data);
                    if contains(&output, want.as_bytes()) {
                        return Ok(());
                    }
                }
                Some(_) => {}
            },
            () = &mut exited => {
                return Err(Error::new(format!("probe child exited before {}", shown(&output))));
            }
            why = ctx.done() => {
                let what = format!("probe output never showed {}", shown(&output));
                return Err(Error::from(why).within(&what));
            }
        }
    }
}

fn contains(output: &[u8], want: &[u8]) -> bool {
    output.windows(want.len()).any(|part| part == want)
}

fn golang_quoted(output: &[u8]) -> String {
    quote(&String::from_utf8_lossy(output))
}
