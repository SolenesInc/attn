use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use attn_foundation::buildinfo;
use attn_rt::files::{self, Fs};
use attn_rt::{CancelCtx, golang, pausepoint, random};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::OutputEvent;
use super::shared_host::{HostIncarnation, HostInfoResult, is_retiring_shared_host};
use super::worker::{
    DEFAULT_RPC_TIMEOUT, Stream, WorkerBackend, WorkerSession, decode, pid_alive,
    with_default_rpc_timeout,
};
use crate::pausepoints;
use crate::pty::Error;
use crate::ptyhost::{self, Artifact, ArtifactEnvironment, HostRegistry};
use crate::ptyworker::{FrameWriter, HostConn, RPC_MAJOR};

const SHARED_HOST_PROBE_CONTRACT: i64 = 1;
const SHARED_HOST_PROBE_COLS: u16 = 97;
const SHARED_HOST_PROBE_ROWS: u16 = 31;
const SHARED_HOST_PROBE_PREFIX: &str = "probe-";

pub struct SharedCandidate {
    pub source: PathBuf,
    pub id: Result<String, Error>,
}

#[derive(Default)]
pub struct Artifacts {
    pinned: Option<Artifact>,
    candidate_verdict: String,
}

/// In Go's names, so each daemon takes the receipts the other wrote.
fn shared_artifact_environment() -> ArtifactEnvironment {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    ArtifactEnvironment {
        os: os.to_string(),
        arch: arch.to_string(),
        core_protocol: RPC_MAJOR,
        snapshot_format: buildinfo::get().snapshot_format.clone(),
        probe_contract: SHARED_HOST_PROBE_CONTRACT,
    }
}

fn passed_artifact(fs: &Fs, dir: &Path, id: &str) -> Option<Artifact> {
    let receipt = ptyhost::read_artifact_receipt(fs, dir, id).ok()?;
    (receipt.passed && receipt.environment == shared_artifact_environment())
        .then(|| ptyhost::stored_artifact(fs, dir, id))
        .flatten()
}

fn last_known_good(fs: &Fs, dir: &Path) -> Option<Artifact> {
    let checked_at = |id: &str| {
        ptyhost::read_artifact_receipt(fs, dir, id)
            .ok()
            .and_then(|receipt| golang::parse_rfc3339(&receipt.checked_at))
    };
    ptyhost::stored_artifact_ids(fs, dir)
        .iter()
        .filter_map(|id| passed_artifact(fs, dir, id))
        .max_by_key(|artifact| checked_at(&artifact.id))
}

impl Artifacts {
    pub fn load(fs: &Fs, dir: &Path, source: PathBuf) -> (SharedCandidate, Artifacts) {
        let id = ptyhost::hash_artifact(fs, &source);
        let pinned = id
            .as_ref()
            .ok()
            .and_then(|id| passed_artifact(fs, dir, id))
            .or_else(|| last_known_good(fs, dir));
        (
            SharedCandidate { source, id },
            Artifacts {
                pinned,
                candidate_verdict: String::new(),
            },
        )
    }
}

struct Probe {
    session: WorkerSession,
    _owner: HostConn,
}

impl WorkerBackend {
    pub fn shared_artifact_ready(&self) -> bool {
        self.artifacts.lock().pinned.is_some()
    }

    async fn candidate_rejection(&self, id: &str) -> Option<String> {
        let verdict = self.artifacts.lock().candidate_verdict.clone();
        if !verdict.is_empty() {
            return Some(verdict);
        }
        let (dir, id) = (self.artifacts_dir.clone(), id.to_string());
        let receipt = files::run(move |fs| ptyhost::read_artifact_receipt(fs, &dir, &id))
            .await
            .ok()?;
        (!receipt.passed && receipt.environment == shared_artifact_environment())
            .then_some(receipt.reason)
    }

    pub async fn launch_artifact(&self) -> Result<Artifact, Error> {
        if let Some(pinned) = &self.artifacts.lock().pinned {
            return Ok(pinned.clone());
        }
        let id = self.candidate.id.clone()?;
        Err(Error::other(match self.candidate_rejection(&id).await {
            Some(reason) => format!("shared PTY host {id} was rejected: {reason}"),
            None => format!("shared PTY host {id} has not passed its check"),
        }))
    }

    pub async fn validate_shared_candidate(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        explicit: bool,
    ) -> Result<(), Error> {
        let _validating = self.validate_lock.lock().await;
        let id = self.candidate.id.clone()?;
        let outcome = self.validate_candidate_locked(ctx, &id, explicit).await;
        self.collect_shared_artifacts(&id).await;
        outcome
    }

    async fn validate_candidate_locked(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        explicit: bool,
    ) -> Result<(), Error> {
        if let Some(reason) = self.candidate_rejection(id).await.filter(|_| !explicit) {
            self.report_rejection(id, &reason);
            return Err(Error::other(format!(
                "shared PTY host {id} was rejected: {reason}"
            )));
        }
        let (dir, source, import) = (
            self.artifacts_dir.clone(),
            self.candidate.source.clone(),
            id.to_string(),
        );
        let imported = files::run(move |fs| {
            let artifact = ptyhost::import_artifact(fs, &dir, &source, &import)?;
            Ok::<_, Error>((passed_artifact(fs, &dir, &artifact.id), artifact))
        });
        let (passed, artifact) = imported.await.map_err(|err| {
            Error::other(format!(
                "pin shared PTY host {}: {err}",
                self.candidate.source.display()
            ))
        })?;
        if let Some(passed) = passed {
            self.promote_shared_artifact(passed).await;
            return Ok(());
        }
        let started = Instant::now();
        match self.probe_shared_artifact(ctx, &artifact).await {
            Ok(()) => {}
            Err(Error::ArtifactRejected(reason)) => {
                return Err(self.reject_shared_artifact(&artifact, &reason).await);
            }
            Err(err) => {
                return Err(Error::other(format!(
                    "shared PTY host {id} could not be checked: {err}"
                )));
            }
        }
        self.record_shared_artifact(&artifact, None).await?;
        self.logf(format!(
            "shared PTY host artifact {id} passed validation in {}ms",
            started.elapsed().as_millis()
        ));
        self.promote_shared_artifact(artifact).await;
        Ok(())
    }

    async fn promote_shared_artifact(&self, artifact: Artifact) {
        let previous = {
            let mut artifacts = self.artifacts.lock();
            if self.candidate.id.as_ref() == Ok(&artifact.id) {
                artifacts.candidate_verdict.clear();
            }
            artifacts
                .pinned
                .replace(artifact.clone())
                .map(|previous| previous.id)
                .unwrap_or_default()
        };
        if previous != artifact.id {
            self.logf(format!(
                "shared PTY host artifact promoted: {} (previous {previous:?})",
                artifact.id
            ));
            pausepoint::at(pausepoints::PTY_HOST_PROMOTED).await;
        }
    }

    async fn record_shared_artifact(
        &self,
        artifact: &Artifact,
        reason: Option<&str>,
    ) -> Result<(), Error> {
        let (dir, id, reason) = (
            self.artifacts_dir.clone(),
            artifact.id.clone(),
            reason.map(String::from),
        );
        let recorded = files::run(move |fs| {
            ptyhost::write_artifact_receipt(
                fs,
                &dir,
                &id,
                shared_artifact_environment(),
                reason.as_deref(),
                SystemTime::now(),
            )
        });
        recorded
            .await
            .map_err(|err| Error::other(format!("record shared PTY host validation: {err}")))
    }

    async fn reject_shared_artifact(&self, artifact: &Artifact, reason: &str) -> Error {
        let reason = format!("shared PTY host build is broken: {reason}");
        {
            let mut artifacts = self.artifacts.lock();
            artifacts.candidate_verdict = reason.clone();
            if artifacts
                .pinned
                .as_ref()
                .is_some_and(|pinned| pinned.id == artifact.id)
            {
                artifacts.pinned = None;
            }
        }
        if let Err(err) = self.record_shared_artifact(artifact, Some(&reason)).await {
            self.logf(format!("shared PTY host artifact {} rejected but not recorded; it is checked again next start: {err}", artifact.id));
        }
        self.report_rejection(&artifact.id, &reason);
        Error::other(format!(
            "shared PTY host {} failed validation: {reason}",
            artifact.id
        ))
    }

    fn report_rejection(&self, id: &str, reason: &str) {
        let fallback = self
            .artifacts
            .lock()
            .pinned
            .as_ref()
            .map(|pinned| pinned.id.clone())
            .unwrap_or_default();
        self.logf(format!(
            "shared PTY host artifact {id} rejected: {reason} (fallback {fallback:?})"
        ));
    }

    async fn collect_shared_artifacts(&self, candidate: &str) {
        let _host = self.host_lock.lock().await;
        let mut keep = vec![candidate.to_string()];
        keep.extend(
            self.artifacts
                .lock()
                .pinned
                .as_ref()
                .map(|pinned| pinned.id.clone()),
        );
        let (dir, hosts) = (
            self.artifacts_dir.clone(),
            ptyhost::host_registry_dir(&self.cfg.data_root, &self.cfg.daemon_instance_id),
        );
        let logf = self.cfg.logf.clone();
        let collected = files::run(move |fs| {
            keep.extend(last_known_good(fs, &dir).map(|artifact| artifact.id));
            let entries = ptyhost::json_files(fs, &hosts)
                .into_iter()
                .filter_map(|path| ptyhost::read_json::<HostRegistry>(fs, &path).ok());
            keep.extend(
                entries
                    .filter(|entry| pid_alive(entry.host_pid))
                    .map(|entry| entry.artifact_id),
            );
            for id in ptyhost::stored_artifact_ids(fs, &dir)
                .into_iter()
                .filter(|id| !keep.contains(id))
            {
                if let Err(err) = fs.remove_dir_all(dir.join(&id)) {
                    logf(format!(
                        "remove retired shared PTY host artifact {id}: {err}"
                    ));
                }
            }
        });
        collected.await;
    }

    async fn probe_shared_artifact(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: &Artifact,
    ) -> Result<(), Error> {
        let nonce = random::hex(8);
        let mut attempt = 0;
        loop {
            let outcome = match self.ensure_shared_host(ctx, Some(artifact)).await {
                Ok(host) => self.round_trip_probe(ctx, artifact, &host, &nonce).await,
                Err(err) => Err(err),
            };
            let Err(err) = outcome else { return Ok(()) };
            if let Some(ended) = ctx.err() {
                return Err(Error::other(format!("{err}: {ended}")));
            }
            if attempt == 0 && is_retiring_shared_host(&err) {
                attempt += 1;
                continue;
            }
            return Err(match err {
                Error::HostNotLaunched(_) | Error::HostNotReady(_) | Error::HostRetired => err,
                err => Error::ArtifactRejected(err.to_string()),
            });
        }
    }

    async fn round_trip_probe(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: &Artifact,
        host: &HostRegistry,
        nonce: &str,
    ) -> Result<(), Error> {
        let inc = HostIncarnation::of_host(host);
        let info = self.shared_host_info(ctx, &inc).await?;
        if !info
            .capabilities
            .iter()
            .any(|capability| capability == ptyhost::CAPABILITY_PROBE_CHILD)
        {
            self.stop_unused_rejected_host(artifact, &inc, &info).await;
            return Err(Error::other("host does not provide the validation probe"));
        }
        let probe = self.spawn_probe(ctx, host, artifact).await?;
        let outcome = self.converse_with_probe(ctx, &probe.session, nonce).await;
        self.release_shared_incarnation_if_unused(&inc).await;
        outcome
    }

    async fn converse_with_probe(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        probe: &WorkerSession,
        nonce: &str,
    ) -> Result<(), Error> {
        let (exited, unwatch, _watch) = self
            .watch_probe_exit(ctx, probe)
            .await
            .map_err(|err| context("watch probe", err))?;
        let _unwatch = unwatch.drop_guard();
        let (attached, stream, mut events) = self
            .attach_session(ctx, probe, "artifact-probe", false)
            .await
            .map_err(|err| context("attach probe", err))?;
        let outcome = async {
            if !attached.running {
                return Err(Error::other("probe child exited before answering"));
            }
            self.resize_session(
                ctx,
                probe,
                SHARED_HOST_PROBE_COLS,
                SHARED_HOST_PROBE_ROWS,
                0,
                0,
            )
            .await
            .map_err(|err| context("resize probe", err))?;
            self.input_session(ctx, probe, format!("{nonce}\r").as_bytes())
                .await
                .map_err(|err| context("send probe input", err))?;
            await_probe_output(
                ctx,
                &mut events,
                &exited,
                &format!("ATTN-PROBE {nonce} {SHARED_HOST_PROBE_COLS}x{SHARED_HOST_PROBE_ROWS}"),
            )
            .await
        }
        .await;
        Stream::close(&stream).await;
        outcome
    }

    async fn spawn_probe(
        &self,
        ctx: &CancelCtx,
        host: &HostRegistry,
        artifact: &Artifact,
    ) -> Result<Probe, Error> {
        let session_id = format!("{SHARED_HOST_PROBE_PREFIX}{}", random::hex(6));
        let workdir = std::env::temp_dir();
        let params = json!({
            "session_id": session_id,
            "agent": "probe",
            "cwd": workdir,
            "cols": 80,
            "rows": 24,
            "theme": super::TerminalTheme::default(),
            "attempts": [{
                "executable": artifact.path,
                "args": [artifact.path.to_string_lossy(), ptyhost::PROBE_CHILD_FLAG],
                "env": ["TERM=xterm-256color"],
                "cwd": workdir,
                "shell_path": "",
            }],
        });
        let (owner, _) = self
            .open_shared_call(
                ctx,
                &HostIncarnation::of_host(host).endpoint(),
                "spawn",
                params,
            )
            .await
            .map_err(|err| context("spawn probe", err))?;
        let session = WorkerSession {
            session_id,
            socket_path: PathBuf::from(&host.socket_path),
            control_token: host.control_token.clone(),
            worker_pid: host.host_pid.into(),
            ..Default::default()
        };
        Ok(Probe {
            session,
            _owner: owner,
        })
    }

    async fn watch_probe_exit(
        &self,
        ctx: &CancelCtx,
        probe: &WorkerSession,
    ) -> Result<(CancellationToken, CancellationToken, FrameWriter), Error> {
        let (ctx, _done) = with_default_rpc_timeout(ctx);
        let mut conn = self.connect_authed(&ctx, probe).await?;
        decode::<serde_json::Value>(
            &probe.session_id,
            self.call_on(&ctx, &mut conn, &probe.session_id, "watch", &json!({}))
                .await?,
            "watch",
        )?;
        let HostConn { mut reader, writer } = conn;
        let (exited, unwatch) = (CancellationToken::new(), CancellationToken::new());
        let (seen, stop) = (exited.clone(), unwatch.clone());
        self.tasks.go("watchProbeExit", async move {
            loop {
                let frame = tokio::select! {
                    _ = stop.cancelled() => return,
                    frame = reader.next() => frame,
                };
                if frame.map_or(true, |frame| frame.kind == "evt" && frame.event == "exit") {
                    return seen.cancel();
                }
            }
        });
        Ok((exited, unwatch, writer))
    }

    async fn stop_unused_rejected_host(
        &self,
        artifact: &Artifact,
        inc: &HostIncarnation,
        info: &HostInfoResult,
    ) {
        let pinned = self
            .artifacts
            .lock()
            .pinned
            .as_ref()
            .is_some_and(|pinned| pinned.id == artifact.id);
        if pinned || !info.session_ids.is_empty() {
            return;
        }
        let (ctx, _done) = CancelCtx::background().with_timeout(DEFAULT_RPC_TIMEOUT);
        if let Err(err) = self
            .call_shared_host(&ctx, inc, "shutdown", json!({}))
            .await
        {
            self.logf(format!(
                "stop rejected shared PTY host at {}: {err}",
                inc.socket_path.display()
            ));
        }
    }
}

fn context(what: &str, err: Error) -> Error {
    match err {
        Error::Io(kind, text) => Error::Io(kind, format!("{what}: {text}")),
        Error::Ctx(_) | Error::HostRetired => err,
        err => Error::other(format!("{what}: {err}")),
    }
}

async fn await_probe_output(
    ctx: &CancelCtx,
    events: &mut mpsc::Receiver<OutputEvent>,
    exited: &CancellationToken,
    want: &str,
) -> Result<(), Error> {
    let mut output: Vec<u8> = Vec::new();
    let tail = |output: &[u8]| {
        String::from_utf8_lossy(&output[output.len().saturating_sub(160)..]).into_owned()
    };
    while !output
        .windows(want.len())
        .any(|window| window == want.as_bytes())
    {
        tokio::select! {
            event = events.recv() => match event {
                None => return Err(Error::other(format!("probe output ended before {want:?} (output {:?})", tail(&output)))),
                Some(OutputEvent::Output { data, .. }) => output.extend_from_slice(&data),
                Some(_) => {}
            },
            _ = exited.cancelled() => return Err(Error::other(format!("probe child exited before {want:?} (output {:?})", tail(&output)))),
            err = ctx.done() => return Err(Error::other(format!("probe output never showed {want:?} (output {:?}): {err}", tail(&output)))),
        }
    }
    Ok(())
}
