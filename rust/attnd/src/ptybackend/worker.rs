use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_rt::files::{self, Fs};
use attn_rt::{CancelCtx, CancelGuard, CtxError, Lifetime, clock, pausepoint};
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use tokio::net::UnixStream;
use tokio::sync::{OnceCell, mpsc};
use tokio_util::sync::CancellationToken;

use super::shared_host::{HostIncarnation, SharedHostControl, SharedMonitors};
use super::shared_host_artifacts::{Artifacts, SharedCandidate};
use super::{
    AttachInfo, Hooks, OutputEvent, RecoveryReport, ResizeResult, TerminalTheme,
    WorkerBackendConfig,
};
use crate::pausepoints;
use crate::pty::{Error, ExitInfo, Observation, RUNTIME_LOST_SIGNAL};
use crate::ptyhost::{self, RegistryEntry};
use crate::ptyworker::{
    AttachResult, EventEnvelope, Frame, FrameReader, FrameWriter, HelloResult, HostConn,
    InfoResult, RPC_MAJOR, RPC_MINOR, RpcError, ScreenSnapshotResult,
};
use crate::{buildinfo, ptyworker};

pub const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(5);
const KILL_RPC_TIMEOUT: Duration = Duration::from_secs(15);
pub const LIVENESS_RPC_TIMEOUT: Duration = Duration::from_secs(2);
const DIAL_TIMEOUT: Duration = Duration::from_secs(2);
const DETACH_WRITE_TIMEOUT: Duration = Duration::from_millis(250);
const STREAM_PUBLISH_WAIT: Duration = Duration::from_millis(250);
const STREAM_EVENT_BUFFER_SIZE: usize = 256;
const STREAM_PRE_EVENT_BUFFER_CAP: usize = 8;
const REMOVED_RUNTIME_EXIT_CODE: i64 = 128 + libc::SIGTERM as i64;

#[derive(Default)]
pub struct WorkerSession {
    pub session_id: String,
    pub socket_path: PathBuf,
    pub registry_path: PathBuf,
    pub control_token: String,
    pub worker_pid: AtomicI32,
    pub child_pid: AtomicI32,
    pub lifecycle_id: String,
    pub control: tokio::sync::Mutex<()>,
    pub state: Mutex<WorkerSessionState>,
}

#[derive(Default)]
pub struct WorkerSessionState {
    pub exit_observed: Option<ExitInfo>,
    pub eviction_started: bool,
    snapshot_format: Option<String>,
}

pub struct WorkerBackend {
    pub(super) cfg: WorkerBackendConfig,
    pub(super) sessions: RwLock<HashMap<String, Arc<WorkerSession>>>,
    hooks: OnceLock<Arc<dyn Hooks>>,
    req_seq: AtomicU64,
    pub(super) host_lock: tokio::sync::Mutex<()>,
    pub(super) shared_controls: Mutex<HashMap<HostIncarnation, Arc<SharedHostControl>>>,
    pub(super) shared_monitors: Mutex<SharedMonitors>,
    pub(super) artifacts_dir: PathBuf,
    pub(super) candidate: SharedCandidate,
    pub(super) validate_lock: tokio::sync::Mutex<()>,
    pub(super) artifacts: Mutex<Artifacts>,
    pub(super) tasks: Lifetime,
}

fn shared_host_binary(fs: &Fs) -> PathBuf {
    let explicit = std::env::var("ATTN_PTY_HOST_BINARY")
        .ok()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(ptyhost::BINARY_NAME)));
    [explicit, beside]
        .into_iter()
        .flatten()
        .find(|path| crate::launchenv::is_executable_file(fs, path))
        .unwrap_or_else(|| PathBuf::from(ptyhost::BINARY_NAME))
}

impl WorkerBackend {
    pub fn new_shared_host(
        fs: &Fs,
        cfg: WorkerBackendConfig,
        tasks: Lifetime,
    ) -> Result<Arc<WorkerBackend>, Error> {
        let binary = cfg
            .binary_path
            .clone()
            .unwrap_or_else(|| shared_host_binary(fs));
        let artifacts_dir = ptyhost::artifacts_dir(&cfg.data_root, &cfg.daemon_instance_id);
        let (candidate, artifacts) = Artifacts::load(fs, &artifacts_dir, binary);
        let root = ptyhost::root(&cfg.data_root, &cfg.daemon_instance_id);
        for dir in ["registry", "sock", "quarantine", "log"] {
            ptyhost::create_private_dir(fs, &root.join(dir))
                .map_err(|err| Error::other(format!("create worker {dir} dir: {err}")))?;
        }
        Ok(Arc::new(WorkerBackend {
            cfg,
            sessions: RwLock::default(),
            hooks: OnceLock::new(),
            req_seq: AtomicU64::new(0),
            host_lock: tokio::sync::Mutex::new(()),
            shared_controls: Mutex::default(),
            shared_monitors: Mutex::default(),
            artifacts_dir,
            candidate,
            validate_lock: tokio::sync::Mutex::new(()),
            artifacts: Mutex::new(artifacts),
            tasks,
        }))
    }

    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        let _ = self.hooks.set(hooks);
    }

    pub(super) fn logf(&self, line: String) {
        (self.cfg.logf)(line);
    }

    pub async fn probe(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        match self.validate_shared_candidate(ctx, true).await {
            Err(err) if self.shared_artifact_ready() => {
                self.logf(format!(
                    "shared PTY host keeps its last-known-good artifact: {err}"
                ));
                Ok(())
            }
            outcome => outcome,
        }
    }

    fn report_exit(&self, session: &WorkerSession, exit_code: i64, signal: &str) {
        let info = ExitInfo {
            id: session.session_id.clone(),
            exit_code,
            signal: signal.to_string(),
            lifecycle_id: session.lifecycle_id.clone(),
        };
        {
            let mut state = session.state.lock();
            if state.exit_observed.is_some() {
                return;
            }
            state.exit_observed = Some(info.clone());
        }
        if let Some(hooks) = self.hooks.get() {
            let applied = clock::process().hold();
            let handled = hooks.on_exit(info);
            self.tasks.go("reportExit", async move {
                handled.await;
                drop(applied);
            });
        }
    }

    pub async fn attach(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        subscriber_id: &str,
        omit_replay: bool,
    ) -> Result<(AttachInfo, Arc<Stream>, mpsc::Receiver<OutputEvent>), Error> {
        let session = self.get_session(id).await?;
        self.attach_session(ctx, &session, subscriber_id, omit_replay)
            .await
    }

    pub(super) async fn attach_session(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
        subscriber_id: &str,
        omit_replay: bool,
    ) -> Result<(AttachInfo, Arc<Stream>, mpsc::Receiver<OutputEvent>), Error> {
        let (ctx, _done) = with_default_rpc_timeout(ctx);
        let mut conn = self.connect_authed(&ctx, session).await?;
        let mut pre_events: Vec<OutputEvent> = Vec::new();
        let request = self.next_req_id("attach");
        let mut params = json!({"subscriber_id": subscriber_id});
        if omit_replay {
            params["omit_replay"] = Value::Bool(true);
        }
        let answer = ctx
            .wait(async {
                conn.writer.request(&request, "attach", "", &params).await?;
                loop {
                    let frame = conn.reader.next().await?;
                    if frame.kind == "evt" {
                        if let Some(event) = convert_worker_event(frame) {
                            if pre_events.len() == STREAM_PRE_EVENT_BUFFER_CAP {
                                pre_events.remove(0);
                            }
                            pre_events.push(event);
                        }
                    } else if frame.id == request {
                        return Ok::<_, Error>(frame);
                    }
                }
            })
            .await??;
        let attached: AttachResult = decode(&session.session_id, answer, "attach")?;
        let (stream, events) = Stream::start(self, conn, &session.session_id, pre_events);
        Ok((
            AttachInfo {
                last_seq: attached.last_seq,
                cols: attached.cols,
                rows: attached.rows,
                pid: attached.pid,
                running: attached.running,
                ghostty_snapshot_b64: attached.ghostty_snapshot,
                ghostty_snapshot_format: attached.ghostty_snapshot_format,
                ghostty_blocks: attached.ghostty_blocks,
                ghostty_placements: attached.ghostty_placements,
                ghostty_scrollback_truncated: attached.ghostty_scrollback_truncated,
            },
            stream,
            events,
        ))
    }

    pub async fn input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        data: &[u8],
    ) -> Result<(), Error> {
        let session = self.get_session(id).await?;
        self.input_session(ctx, &session, data).await
    }

    pub(super) async fn input_session(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
        data: &[u8],
    ) -> Result<(), Error> {
        let params = json!({"data": ptyworker::b64::encode(data)});
        match self
            .call_shared_persistent(ctx, session, "input", params)
            .await
        {
            Ok(_) => Ok(()),
            Err(err) => {
                self.logf(format!(
                    "worker backend input failed: session={} bytes={} err={err}",
                    session.session_id,
                    data.len()
                ));
                Err(err)
            }
        }
    }

    pub async fn resize(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        cols: u16,
        rows: u16,
        xpixel: u16,
        ypixel: u16,
    ) -> Result<ResizeResult, Error> {
        let session = self.get_session(id).await?;
        self.resize_session(ctx, &session, cols, rows, xpixel, ypixel)
            .await
    }

    pub(super) async fn resize_session(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
        cols: u16,
        rows: u16,
        xpixel: u16,
        ypixel: u16,
    ) -> Result<ResizeResult, Error> {
        let (_, answer) = self
            .call_shared_persistent(
                ctx,
                session,
                "resize",
                json!({"cols": cols, "rows": rows, "xpixel": xpixel, "ypixel": ypixel}),
            )
            .await?;
        let result: ptyworker::ResizeResult = decode(&session.session_id, answer, "resize")?;
        Ok(ResizeResult {
            stream_ordered: result.stream_ordered.unwrap_or(false),
        })
    }

    pub async fn set_theme(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        theme: &TerminalTheme,
    ) -> Result<(), Error> {
        let session = self.get_session(id).await?;
        self.call_shared_persistent(ctx, &session, "set_theme", json!(theme))
            .await
            .map(|_| ())
    }

    pub async fn kill(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        signal: &str,
    ) -> Result<(), Error> {
        let session = self.get_session(id).await?;
        let (ctx, _done) = with_rpc_timeout(ctx, KILL_RPC_TIMEOUT);
        let _control = session.control.lock().await;
        self.call_ending_locked(&ctx, &session, "signal", json!({"signal": signal}))
            .await
    }

    pub async fn remove(self: &Arc<Self>, ctx: &CancelCtx, id: &str) -> Result<(), Error> {
        let session = self.get_session(id).await?;
        self.remove_session(ctx, &session).await
    }

    pub async fn remove_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        lifecycle_id: &str,
    ) -> Result<(), Error> {
        let session = self.sessions.read().get(id).cloned();
        match session.filter(|session| session.lifecycle_id == lifecycle_id) {
            None => Err(Error::SessionNotFound(id.to_string())),
            Some(session) => self.remove_session(ctx, &session).await,
        }
    }

    async fn remove_session(
        &self,
        ctx: &CancelCtx,
        session: &Arc<WorkerSession>,
    ) -> Result<(), Error> {
        let (ctx, _done) = with_rpc_timeout(ctx, KILL_RPC_TIMEOUT);
        let outcome = {
            let _control = session.control.lock().await;
            let outcome = self
                .call_ending_locked(&ctx, session, "remove", json!({}))
                .await;
            if outcome.as_ref().err().is_none_or(Error::gone) {
                self.forget_session(session).await;
                self.report_exit(session, REMOVED_RUNTIME_EXIT_CODE, "SIGTERM");
            }
            outcome
        };
        if outcome.as_ref().is_err_and(Error::gone) {
            prune_session_files(&session.registry_path).await;
        }
        outcome
    }

    async fn call_ending_locked(
        &self,
        ctx: &CancelCtx,
        session: &Arc<WorkerSession>,
        method: &str,
        params: Value,
    ) -> Result<(), Error> {
        if !self.holds(session) {
            return Err(Error::SessionNotFound(session.session_id.clone()));
        }
        self.call_one_shot(ctx, session, method, params)
            .await
            .map(|_| ())
    }

    pub(super) fn holds(&self, session: &Arc<WorkerSession>) -> bool {
        self.sessions
            .read()
            .get(&session.session_id)
            .is_some_and(|current| Arc::ptr_eq(current, session))
    }

    async fn forget_session(&self, session: &Arc<WorkerSession>) {
        {
            let mut sessions = self.sessions.write();
            if sessions
                .get(&session.session_id)
                .is_some_and(|current| Arc::ptr_eq(current, session))
            {
                sessions.remove(&session.session_id);
            }
        }
        self.release_shared_incarnation_if_unused(&HostIncarnation::of(session))
            .await;
    }

    pub fn terminal_ids(&self) -> Vec<String> {
        self.sessions.read().keys().cloned().collect()
    }

    pub fn runtime_lifecycle(&self, id: &str) -> Option<String> {
        self.sessions
            .read()
            .get(id)
            .map(|session| session.lifecycle_id.clone())
    }

    pub async fn recover(self: &Arc<Self>, ctx: &CancelCtx) -> Result<RecoveryReport, Error> {
        let mut report = RecoveryReport::default();
        for (path, entry) in ptyhost::read_registries::<RegistryEntry>(self.registry_dir()).await {
            if let Some(err) = ctx.err() {
                return Err(err.into());
            }
            let entry = match entry {
                Ok(entry)
                    if entry.version == 1
                        && !entry.session_id.is_empty()
                        && !entry.socket_path.is_empty()
                        && validate_session_id(&entry.session_id) =>
                {
                    entry
                }
                _ => {
                    report.pruned += 1;
                    prune_session_files(&path).await;
                    continue;
                }
            };
            if ptyhost::validate_socket_path(
                &self.cfg.data_root,
                &self.cfg.daemon_instance_id,
                Path::new(&entry.socket_path),
            )
            .is_err()
            {
                report.failed += 1;
                self.quarantine_registry(&path, "socket_path_mismatch")
                    .await;
                continue;
            }
            if entry.daemon_instance_id != self.cfg.daemon_instance_id {
                report.failed += 1;
                self.quarantine_registry(&path, "ownership_mismatch").await;
                self.logf(format!("PTY recovery ownership mismatch for session {} (pid={}): preserving the process", entry.session_id, entry.worker_pid));
                continue;
            }
            if !pid_alive(entry.worker_pid) {
                report.pruned += 1;
                prune_session_files(&path).await;
                continue;
            }
            let session = Arc::new(session_of(entry, path.clone()));
            if let Err(err) = self.probe_recovery_info(ctx, &session).await {
                if err.gone() {
                    report.pruned += 1;
                    prune_session_files(&path).await;
                } else if is_transient_recovery_error(&err) {
                    report.missing += 1;
                    self.logf(format!(
                        "worker recovery transient failure: session={} err={err}",
                        session.session_id
                    ));
                } else {
                    report.failed += 1;
                    self.quarantine_registry(&path, "rpc_unavailable").await;
                }
                continue;
            }
            let target = self
                .sessions
                .write()
                .entry(session.session_id.clone())
                .or_insert(session)
                .clone();
            self.start_shared_host_monitor(&target);
            report.recovered += 1;
        }
        Ok(report)
    }

    pub async fn session_info(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
    ) -> Result<InfoResult, Error> {
        let session = self.get_session(id).await?;
        self.call_info(ctx, &session).await
    }

    pub async fn screen_snapshot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
    ) -> Result<ScreenSnapshotResult, Error> {
        let session = self.get_session(id).await?;
        let answer = self
            .call_one_shot(ctx, &session, "snapshot", json!({}))
            .await?;
        decode(id, answer, "snapshot")
    }

    pub async fn read_text(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        mode: &str,
        lines: i64,
    ) -> Result<Value, Error> {
        let session = self.get_session(id).await?;
        let mut params = json!({"mode": mode});
        if lines != 0 {
            params["lines"] = json!(lines);
        }
        let answer = self
            .call_one_shot(ctx, &session, "read_text", params)
            .await?;
        decode(id, answer, "read_text")
    }

    pub async fn session_likely_alive(&self, ctx: &CancelCtx, id: &str) -> Result<bool, Error> {
        if !validate_session_id(id) {
            return Ok(false);
        }
        let registry_path =
            ptyhost::session_registry_path(&self.cfg.data_root, &self.cfg.daemon_instance_id, id);
        let entry: RegistryEntry = match ptyhost::read_registry(&registry_path).await {
            Ok(entry) => entry,
            Err(err) if err.gone() => return Ok(false),
            Err(err) => {
                return Err(Error::other(format!(
                    "read worker registry for {id}: {err}"
                )));
            }
        };
        let socket_path = PathBuf::from(&entry.socket_path);
        let ours =
            entry.session_id == id && entry.daemon_instance_id == self.cfg.daemon_instance_id;
        let valid = ours
            && ptyhost::validate_socket_path(
                &self.cfg.data_root,
                &self.cfg.daemon_instance_id,
                &socket_path,
            )
            .is_ok();
        if !valid || !pid_alive(entry.worker_pid) || !exists(&socket_path).await {
            return Ok(false);
        }
        let (ctx, _done) = ctx.with_timeout(LIVENESS_RPC_TIMEOUT);
        match self
            .call_one_shot(&ctx, &session_of(entry, registry_path), "health", json!({}))
            .await
        {
            Ok(_) => Ok(true),
            Err(err) if err.gone() => Ok(false),
            Err(err) => Err(Error::other(format!(
                "worker liveness probe failed for {id}: {err}"
            ))),
        }
    }

    pub async fn shutdown(&self) {
        self.close_shared_monitors().await;
        self.close_shared_controls().await;
        self.tasks.end();
        self.tasks.wait(|line| self.logf(line.to_string())).await;
    }

    pub(super) fn registry_dir(&self) -> PathBuf {
        ptyhost::registry_dir(&self.cfg.data_root, &self.cfg.daemon_instance_id)
    }

    pub(super) fn next_req_id(&self, prefix: &str) -> String {
        format!(
            "{prefix}-{}",
            self.req_seq.fetch_add(1, Ordering::Relaxed) + 1
        )
    }

    async fn get_session(self: &Arc<Self>, session_id: &str) -> Result<Arc<WorkerSession>, Error> {
        let not_found = || Error::SessionNotFound(session_id.to_string());
        if !validate_session_id(session_id) {
            return Err(not_found());
        }
        if let Some(session) = self.sessions.read().get(session_id) {
            return Ok(session.clone());
        }
        let registry_path = ptyhost::session_registry_path(
            &self.cfg.data_root,
            &self.cfg.daemon_instance_id,
            session_id,
        );
        let entry: RegistryEntry = ptyhost::read_registry(&registry_path).await.map_err(|err| {
            if !err.gone() {
                self.logf(format!("worker backend getSession: read registry failed: session={session_id} err={err}"));
            }
            not_found()
        })?;
        if entry.session_id != session_id || entry.daemon_instance_id != self.cfg.daemon_instance_id
        {
            return Err(not_found());
        }
        if ptyhost::validate_socket_path(
            &self.cfg.data_root,
            &self.cfg.daemon_instance_id,
            Path::new(&entry.socket_path),
        )
        .is_err()
        {
            self.quarantine_registry(&registry_path, "socket_path_mismatch")
                .await;
            return Err(not_found());
        }
        if !pid_alive(entry.worker_pid) || !exists(Path::new(&entry.socket_path)).await {
            prune_session_files(&registry_path).await;
            return Err(not_found());
        }
        let session = Arc::new(session_of(entry, registry_path.clone()));
        let (probe, _done) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        if let Err(err) = self.probe_recovery_info(&probe, &session).await {
            if err.gone() {
                prune_session_files(&registry_path).await;
                return Err(not_found());
            }
            return Err(err);
        }
        let current = self
            .sessions
            .write()
            .entry(session_id.to_string())
            .or_insert(session.clone())
            .clone();
        if Arc::ptr_eq(&current, &session) {
            self.start_shared_host_monitor(&session);
        }
        Ok(current)
    }

    pub(super) async fn call_info(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
    ) -> Result<InfoResult, Error> {
        let answer = self.call_one_shot(ctx, session, "info", json!({})).await?;
        decode(&session.session_id, answer, "info")
    }

    pub(super) async fn connect_authed(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
    ) -> Result<HostConn, Error> {
        let (conn, hello) = ctx
            .wait(async {
                let socket =
                    tokio::time::timeout(DIAL_TIMEOUT, UnixStream::connect(&session.socket_path))
                        .await
                        .map_err(|_| Error::Ctx(CtxError::DeadlineExceeded))??;
                let (source, sink) = socket.into_split();
                let mut conn = HostConn {
                    reader: FrameReader::new(source),
                    writer: FrameWriter::new(sink),
                };
                let id = self.next_req_id("hello");
                let mut params = json!({
                    "rpc_major": RPC_MAJOR,
                    "rpc_minor": RPC_MINOR,
                    "daemon_instance_id": self.cfg.daemon_instance_id,
                    "control_token": session.control_token,
                    "snapshot_format": buildinfo::SNAPSHOT_FORMAT,
                });
                if !session.session_id.is_empty() {
                    params["session_id"] = json!(session.session_id);
                }
                conn.writer.request(&id, "hello", "", &params).await?;
                let hello = conn.reader.response(&id).await?;
                Ok::<_, Error>((conn, hello))
            })
            .await??;
        let hello: HelloResult = decode(&session.session_id, hello, "hello")?;
        if hello.rpc_major != RPC_MAJOR {
            return Err(Error::other(format!(
                "worker rpc version incompatible: got={}.{} supported={RPC_MAJOR}.0..{RPC_MAJOR}.{RPC_MINOR}",
                hello.rpc_major, hello.rpc_minor
            )));
        }
        if hello.daemon_instance_id != self.cfg.daemon_instance_id
            || hello.session_id != session.session_id
        {
            return Err(Error::other("worker identity mismatch"));
        }
        let changed = {
            let mut state = session.state.lock();
            state.snapshot_format.replace(hello.snapshot_format.clone())
                != Some(hello.snapshot_format)
        };
        if changed
            && !session.session_id.is_empty()
            && let Some(hooks) = self.hooks.get()
        {
            hooks.on_terminal_build(session.session_id.clone()).await;
        }
        Ok(conn)
    }

    pub(super) async fn call_on(
        &self,
        ctx: &CancelCtx,
        conn: &mut HostConn,
        session_id: &str,
        method: &str,
        params: &Value,
    ) -> Result<Frame, Error> {
        let id = self.next_req_id(method);
        let answer = ctx
            .wait(async {
                conn.writer.request(&id, method, "", params).await?;
                conn.reader.response(&id).await
            })
            .await??;
        accepted(session_id, answer)
    }

    pub(super) async fn call_one_shot(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
        method: &str,
        params: Value,
    ) -> Result<Frame, Error> {
        self.open_shared_call(ctx, session, method, params)
            .await
            .map(|(_, answer)| answer)
    }

    pub(super) async fn open_shared_call(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
        method: &str,
        params: Value,
    ) -> Result<(HostConn, Frame), Error> {
        let (ctx, _done) = with_default_rpc_timeout(ctx);
        let mut conn = self.connect_authed(&ctx, session).await?;
        let answer = self
            .call_on(&ctx, &mut conn, &session.session_id, method, &params)
            .await?;
        Ok((conn, answer))
    }

    async fn quarantine_registry(&self, path: &Path, reason: &str) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let dest = ptyhost::root(&self.cfg.data_root, &self.cfg.daemon_instance_id)
            .join("quarantine")
            .join(format!("{name}.{reason}.{at}"));
        let (from, to) = (path.to_path_buf(), dest.clone());
        match files::run(move |fs| fs.rename(from, to)).await {
            Ok(()) => self.logf(format!(
                "worker registry quarantined: path={} reason={reason} dest={}",
                path.display(),
                dest.display()
            )),
            Err(err) => self.logf(format!(
                "worker registry quarantine failed: path={} reason={reason} err={err}",
                path.display()
            )),
        }
    }

    pub(super) async fn evict_lost_session(&self, session: Arc<WorkerSession>) {
        self.force_session_eviction(&session).await;
        self.report_exit(&session, 1, RUNTIME_LOST_SIGNAL);
    }

    async fn force_session_eviction(&self, session: &Arc<WorkerSession>) {
        let worker_pid = session.worker_pid.load(Ordering::Relaxed);
        self.forget_session(session).await;
        self.end_process_group_outliving_runtime(session, worker_pid)
            .await;
        prune_session_files(&session.registry_path).await;
    }

    async fn end_process_group_outliving_runtime(&self, session: &WorkerSession, worker_pid: i32) {
        if pid_alive(worker_pid) {
            return;
        }
        let Ok(entry) = ptyhost::read_registry::<RegistryEntry>(&session.registry_path).await
        else {
            return;
        };
        if entry.worker_pid != worker_pid || entry.child_pid <= 0 {
            return;
        }
        let killed = unsafe { libc::kill(-entry.child_pid, libc::SIGKILL) } == 0;
        if killed {
            self.logf(format!("worker backend: killed process group {} of session {}, which outlived its runtime {worker_pid}", entry.child_pid, session.session_id));
        }
    }

    pub(super) async fn handle_lifecycle_event(
        &self,
        session: &WorkerSession,
        event: EventEnvelope,
    ) {
        let Some(hooks) = self.hooks.get() else {
            return;
        };
        let id = session.session_id.clone();
        match event.event.as_str() {
            "title_changed" => {
                if let Some(title) = event.title {
                    hooks.on_title(id, title).await;
                }
            }
            "state_changed" => {
                let claim = event
                    .state
                    .as_deref()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if !claim.is_empty() {
                    let observed = event
                        .state_observed_at
                        .as_deref()
                        .and_then(attn_rt::golang::parse_rfc3339);
                    let at = observed.map_or_else(
                        || clock::process().wall(),
                        |at| clock::process().wall_at(at),
                    );
                    let source = event
                        .state_source
                        .filter(|source| !source.is_empty())
                        .unwrap_or_else(|| "unknown".to_string());
                    hooks
                        .on_state(
                            id,
                            Observation {
                                source,
                                claim,
                                at: Some(at),
                            },
                        )
                        .await;
                }
            }
            "exit" => self.report_exit(
                session,
                event.exit_code.unwrap_or(0),
                event.exit_signal.as_deref().unwrap_or_default(),
            ),
            "teardown_escalated" => {
                if let (Some(reason), Some(signal)) = (event.reason, event.exit_signal) {
                    self.logf(format!(
                        "session teardown escalated for {id}: requested={} escalation={}",
                        reason.trim(),
                        signal.trim()
                    ));
                }
            }
            _ => {}
        }
    }

    async fn probe_recovery_info(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
    ) -> Result<(), Error> {
        let mut backoff = Duration::from_millis(100);
        let mut attempt = 0;
        loop {
            if let Some(err) = ctx.err() {
                return Err(err.into());
            }
            let (limited, _done) = ctx.with_timeout(LIVENESS_RPC_TIMEOUT);
            let err = match self.call_info(&limited, session).await {
                Ok(_) => return Ok(()),
                Err(err) => err,
            };
            attempt += 1;
            if !is_transient_recovery_error(&err) || attempt == 3 {
                return Err(err);
            }
            ctx.wait(tokio::time::sleep(backoff)).await?;
            backoff *= 2;
        }
    }
}

fn session_of(entry: RegistryEntry, registry_path: PathBuf) -> WorkerSession {
    WorkerSession {
        session_id: entry.session_id,
        socket_path: PathBuf::from(entry.socket_path),
        registry_path,
        control_token: entry.control_token,
        worker_pid: AtomicI32::new(entry.worker_pid),
        child_pid: AtomicI32::new(entry.child_pid),
        ..Default::default()
    }
}

pub(super) fn accepted(session_id: &str, answer: Frame) -> Result<Frame, Error> {
    if answer.ok {
        Ok(answer)
    } else {
        Err(rpc_error(session_id, answer.error))
    }
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(
    session_id: &str,
    answer: Frame,
    method: &str,
) -> Result<T, Error> {
    let answer = accepted(session_id, answer)?;
    let raw = answer.result.as_deref().map_or("null", |raw| raw.get());
    serde_json::from_str(raw)
        .map_err(|err| Error::other(format!("decode shared PTY host {method} result: {err}")))
}

fn rpc_error(session_id: &str, error: Option<RpcError>) -> Error {
    let Some(error) = error else {
        return Error::other("worker rpc error");
    };
    match error.code.as_str() {
        "session_not_found" => Error::SessionNotFound(session_id.to_string()),
        "input_queue_full" => Error::InputQueueFull(error.message),
        "image_not_found" => Error::Rpc(format!("kitty image not found: {}", error.message)),
        _ => Error::Rpc(error.message),
    }
}

async fn prune_session_files(registry_path: &Path) {
    ptyhost::remove_files(vec![registry_path.to_path_buf()]).await;
}

async fn exists(path: &Path) -> bool {
    let path = path.to_path_buf();
    files::run(move |fs| fs.metadata(path)).await.is_ok()
}

pub fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let found = unsafe { libc::kill(pid, 0) } == 0;
    found || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

pub(super) fn is_retryable_persistent_conn_error(err: &Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        err,
        Error::Ctx(CtxError::DeadlineExceeded)
            | Error::Io(
                UnexpectedEof
                    | BrokenPipe
                    | ConnectionReset
                    | ConnectionRefused
                    | NotFound
                    | NotConnected
                    | ConnectionAborted
                    | TimedOut,
                _
            )
    )
}

fn is_transient_recovery_error(err: &Error) -> bool {
    use std::io::ErrorKind::*;
    match err {
        Error::Ctx(CtxError::DeadlineExceeded) => true,
        Error::Io(kind, _) => matches!(
            kind,
            TimedOut | WouldBlock | ConnectionRefused | ConnectionReset | BrokenPipe
        ),
        other => {
            let text = other.to_string().to_lowercase();
            [
                "timeout",
                "temporarily unavailable",
                "connection refused",
                "connection reset",
                "broken pipe",
            ]
            .iter()
            .any(|token| text.contains(token))
        }
    }
}

pub fn validate_session_id(session_id: &str) -> bool {
    let id = session_id.trim();
    !id.is_empty()
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

fn with_rpc_timeout(ctx: &CancelCtx, limit: Duration) -> (CancelCtx, Option<CancelGuard>) {
    if ctx.deadline().is_some() {
        return (ctx.clone(), None);
    }
    let (ctx, guard) = ctx.with_timeout(limit);
    (ctx, Some(guard))
}

pub(super) fn with_default_rpc_timeout(ctx: &CancelCtx) -> (CancelCtx, Option<CancelGuard>) {
    with_rpc_timeout(ctx, DEFAULT_RPC_TIMEOUT)
}

pub(super) fn convert_worker_event(event: EventEnvelope) -> Option<OutputEvent> {
    match event.event.as_str() {
        "output" => event.data.map(|data| OutputEvent::Output {
            data,
            seq: event.seq.unwrap_or(0),
        }),
        "desync" => Some(OutputEvent::Desync {
            reason: event.reason.unwrap_or_default(),
        }),
        "resize" => Some(OutputEvent::Resize {
            cols: event.cols?,
            rows: event.rows?,
            xpixel: event.xpixel.unwrap_or(0),
            ypixel: event.ypixel.unwrap_or(0),
        }),
        "kitty_placements" => Some(OutputEvent::Placements {
            seq: event.seq.unwrap_or(0),
            placements: event.placements,
        }),
        _ => None,
    }
}

pub struct Stream {
    session_id: String,
    detach_req_id: String,
    logf: super::Logf,
    writer: Mutex<Option<FrameWriter>>,
    done: CancellationToken,
    read_ended: CancellationToken,
    closed: OnceCell<()>,
}

impl Stream {
    fn start(
        backend: &WorkerBackend,
        conn: HostConn,
        session_id: &str,
        pre: Vec<OutputEvent>,
    ) -> (Arc<Stream>, mpsc::Receiver<OutputEvent>) {
        let (events, received) = mpsc::channel(STREAM_EVENT_BUFFER_SIZE);
        let stream = Arc::new(Stream {
            session_id: session_id.to_string(),
            detach_req_id: backend.next_req_id("detach"),
            logf: backend.cfg.logf.clone(),
            writer: Mutex::new(Some(conn.writer)),
            done: CancellationToken::new(),
            read_ended: CancellationToken::new(),
            closed: OnceCell::new(),
        });
        let reading = stream.clone();
        let started = backend.tasks.go("ptyStream", async move {
            reading.read_loop(conn.reader, events, pre).await;
            (reading.logf)(format!(
                "worker stream closed: session={}",
                reading.session_id
            ));
            reading.read_ended.cancel();
        });
        if !started {
            stream.read_ended.cancel();
        }
        (stream, received)
    }

    pub async fn close(&self) {
        self.closed
            .get_or_init(|| async {
                (self.logf)(format!(
                    "worker stream close requested: session={}",
                    self.session_id
                ));
                self.done.cancel();
                let writer = self.writer.lock().take();
                if let Some(mut writer) = writer {
                    let _ = tokio::time::timeout(
                        DETACH_WRITE_TIMEOUT,
                        writer.request(&self.detach_req_id, "detach", "", &json!({})),
                    )
                    .await;
                }
                self.read_ended.cancelled().await;
            })
            .await;
    }

    async fn read_loop(
        &self,
        mut reader: FrameReader,
        events: mpsc::Sender<OutputEvent>,
        pre: Vec<OutputEvent>,
    ) {
        for event in pre {
            if !self.publish(&events, event).await {
                return;
            }
        }
        loop {
            let frame = tokio::select! {
                biased;
                _ = self.done.cancelled() => return,
                frame = reader.next() => frame,
            };
            let frame = match frame {
                Ok(frame) => frame,
                Err(err) => {
                    (self.logf)(format!(
                        "worker stream read loop exit: session={} err={err}",
                        self.session_id
                    ));
                    return;
                }
            };
            let Some(event) = (frame.kind == "evt")
                .then_some(frame)
                .and_then(convert_worker_event)
            else {
                continue;
            };
            if matches!(event, OutputEvent::Output { .. }) {
                pausepoint::at(pausepoints::PTY_STREAM_READ).await;
            }
            if !self.publish(&events, event).await {
                return;
            }
        }
    }

    async fn publish(&self, events: &mpsc::Sender<OutputEvent>, event: OutputEvent) -> bool {
        let described = |what: &str| {
            format!(
                "worker stream publish {what}: session={} kind={} seq={}",
                self.session_id,
                event.kind(),
                event.seq()
            )
        };
        let mut logged_wait = false;
        loop {
            tokio::select! {
                biased;
                _ = self.done.cancelled() => {
                    (self.logf)(described("aborted after close"));
                    return false;
                }
                room = events.reserve() => {
                    let Ok(room) = room else { return false };
                    if logged_wait {
                        (self.logf)(described("resumed"));
                    }
                    room.send(event);
                    return true;
                }
                _ = tokio::time::sleep(STREAM_PUBLISH_WAIT), if !logged_wait => {
                    (self.logf)(format!("{} reason=backpressure", described("blocked")));
                    logged_wait = true;
                }
            }
        }
    }
}
