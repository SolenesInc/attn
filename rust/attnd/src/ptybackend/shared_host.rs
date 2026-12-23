use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use attn_rt::{CancelCtx, clock, files, pausepoint, process};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::SpawnOptions;
use super::worker::{
    DEFAULT_RPC_TIMEOUT, LIVENESS_RPC_TIMEOUT, WorkerBackend, WorkerSession, accepted, decode,
    is_retryable_persistent_conn_error, pid_alive, validate_session_id, with_default_rpc_timeout,
};
use crate::pty::Error;
use crate::pty_launch;
use crate::ptyhost::{self, Artifact, HostRegistry};
use crate::ptyworker::{EventEnvelope, Frame, HostConn};
use crate::{pausepoints, random};

const MONITOR_RETRY_INTERVAL: Duration = Duration::from_secs(1);
const WATCH_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const POLLER_UNREACHABLE_AFTER: Duration = Duration::from_secs(30);
const SPAWN_READY_TIMEOUT: Duration = Duration::from_secs(45);
const SHARED_HOST_READY_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostIncarnation {
    pub socket_path: PathBuf,
    pub control_token: String,
}

impl HostIncarnation {
    pub fn of(session: &WorkerSession) -> HostIncarnation {
        HostIncarnation {
            socket_path: session.socket_path.clone(),
            control_token: session.control_token.clone(),
        }
    }

    pub fn of_host(host: &HostRegistry) -> HostIncarnation {
        HostIncarnation {
            socket_path: PathBuf::from(&host.socket_path),
            control_token: host.control_token.clone(),
        }
    }

    pub fn endpoint(&self) -> WorkerSession {
        WorkerSession {
            socket_path: self.socket_path.clone(),
            control_token: self.control_token.clone(),
            ..Default::default()
        }
    }
}

pub struct SharedHostControl {
    incarnation: HostIncarnation,
    retired: AtomicBool,
    conn: tokio::sync::Mutex<Option<HostConn>>,
}

#[derive(Default)]
pub struct SharedMonitors {
    running: HashMap<HostIncarnation, Arc<SharedHostMonitor>>,
    stopping: bool,
}

pub struct SharedHostMonitor {
    incarnation: HostIncarnation,
    stop: CancellationToken,
    done: CancellationToken,
    stopping: AtomicBool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HostInfoResult {
    pub session_ids: Vec<String>,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SpawnResult {
    pub host_pid: i32,
    pub child_pid: i32,
    pub attempt_index: usize,
}

enum ControlCall {
    Undelivered(Error),
    Delivered(Box<Result<Frame, Error>>),
}

impl WorkerBackend {
    /// Answers whether the call was sent a second time, and what the host said.
    pub async fn call_shared_persistent(
        &self,
        ctx: &CancelCtx,
        session: &WorkerSession,
        method: &str,
        params: Value,
    ) -> Result<(bool, Frame), Error> {
        let (ctx, _done) = with_default_rpc_timeout(ctx);
        let control = self.shared_control(&HostIncarnation::of(session));
        let mut held = control.conn.lock().await;
        if control.retired.load(Ordering::Relaxed) {
            drop(held);
            return Box::pin(self.call_shared_persistent(&ctx, session, method, params)).await;
        }
        let mut retried = false;
        loop {
            let conn = match held.take() {
                Some(conn) => conn,
                None => {
                    self.connect_authed(&ctx, &control.incarnation.endpoint())
                        .await?
                }
            };
            match self
                .call_on_shared_control(&ctx, &mut held, conn, &session.session_id, method, &params)
                .await
            {
                ControlCall::Delivered(answer) => return (*answer).map(|answer| (retried, answer)),
                ControlCall::Undelivered(err)
                    if retried
                        || !is_retryable_persistent_conn_error(&err)
                        || ctx.err().is_some() =>
                {
                    return Err(err);
                }
                ControlCall::Undelivered(_) => retried = true,
            }
        }
    }

    fn shared_control(&self, inc: &HostIncarnation) -> Arc<SharedHostControl> {
        let mut controls = self.shared_controls.lock();
        controls
            .entry(inc.clone())
            .or_insert_with(|| {
                Arc::new(SharedHostControl {
                    incarnation: inc.clone(),
                    retired: AtomicBool::new(false),
                    conn: tokio::sync::Mutex::new(None),
                })
            })
            .clone()
    }

    /// Owns the connection while a reply is owed, and gives it back only after a whole reply: any other way out drops it.
    async fn call_on_shared_control(
        &self,
        ctx: &CancelCtx,
        held: &mut Option<HostConn>,
        mut conn: HostConn,
        session_id: &str,
        method: &str,
        params: &Value,
    ) -> ControlCall {
        let id = self.next_req_id(method);
        match ctx
            .wait(conn.writer.request(&id, method, session_id, params))
            .await
        {
            Ok(Ok(())) => {}
            Ok(Err(err)) => return ControlCall::Undelivered(err),
            Err(err) => return ControlCall::Undelivered(err.into()),
        }
        let answer = match ctx.wait(conn.reader.response(&id)).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(err)) => return ControlCall::Delivered(Box::new(Err(err))),
            Err(err) => return ControlCall::Delivered(Box::new(Err(err.into()))),
        };
        *held = Some(conn);
        ControlCall::Delivered(Box::new(accepted(session_id, answer)))
    }

    pub async fn close_shared_controls(&self) {
        let controls: Vec<_> = self
            .shared_controls
            .lock()
            .drain()
            .map(|(_, control)| control)
            .collect();
        for control in controls {
            retire(&control).await;
        }
    }

    async fn close_shared_control(&self, inc: &HostIncarnation) {
        let control = self.shared_controls.lock().remove(inc);
        if let Some(control) = control {
            retire(&control).await;
        }
    }

    pub async fn release_shared_incarnation_if_unused(&self, inc: &HostIncarnation) {
        if !self.shared_host_sessions(inc).is_empty() {
            return;
        }
        self.close_shared_control(inc).await;
        let mut monitors = self.shared_monitors.lock();
        if let Some(monitor) = monitors.running.get(inc).cloned()
            && self.drop_monitor_if_unused_locked(&mut monitors, &monitor)
        {
            monitor.stop.cancel();
        }
    }

    pub fn start_shared_host_monitor(self: &Arc<Self>, session: &Arc<WorkerSession>) {
        let inc = HostIncarnation::of(session);
        let mut monitors = self.shared_monitors.lock();
        if monitors.stopping {
            return;
        }
        if let Some(monitor) = monitors.running.get(&inc) {
            if !monitor.stopping.load(Ordering::Relaxed) {
                let (backend, session) = (self.clone(), session.clone());
                self.tasks.go("syncSharedSessionLifecycle", async move {
                    backend.sync_shared_session_lifecycle(&session).await
                });
            }
            return;
        }
        let monitor = Arc::new(SharedHostMonitor {
            incarnation: inc.clone(),
            stop: CancellationToken::new(),
            done: CancellationToken::new(),
            stopping: AtomicBool::new(false),
        });
        monitors.running.insert(inc, monitor.clone());
        let backend = self.clone();
        self.tasks.go("sharedHostMonitor", async move {
            backend.serve_shared_host_monitor(&monitor).await;
            let mut monitors = backend.shared_monitors.lock();
            if monitors
                .running
                .get(&monitor.incarnation)
                .is_some_and(|current| Arc::ptr_eq(current, &monitor))
            {
                monitors.running.remove(&monitor.incarnation);
            }
            drop(monitors);
            monitor.done.cancel();
        });
    }

    async fn serve_shared_host_monitor(self: &Arc<Self>, monitor: &Arc<SharedHostMonitor>) {
        let mut unreachable_at: Option<Instant> = None;
        loop {
            let Err(err) = self.run_shared_host_monitor(monitor).await else {
                return;
            };
            if monitor.stop.is_cancelled()
                || self.drop_monitor_if_unused_locked(&mut self.shared_monitors.lock(), monitor)
            {
                return;
            }
            let sessions = self.shared_host_sessions(&monitor.incarnation);
            let socket = monitor.incarnation.socket_path.display();
            self.logf(format!(
                "shared PTY host lifecycle stream disconnected at {socket}: {err}"
            ));
            match self.shared_host_likely_alive(monitor, &sessions).await {
                Ok(false) => return self.notify_shared_host_lost(&monitor.incarnation).await,
                Ok(true) => unreachable_at = None,
                Err(probe) => {
                    let since = *unreachable_at.get_or_insert_with(Instant::now);
                    if since.elapsed() >= POLLER_UNREACHABLE_AFTER {
                        self.logf(format!(
                            "shared PTY host remained unreachable at {socket}: {probe}"
                        ));
                        return self.notify_shared_host_lost(&monitor.incarnation).await;
                    }
                }
            }
            tokio::select! {
                _ = monitor.stop.cancelled() => return,
                _ = tokio::time::sleep(MONITOR_RETRY_INTERVAL) => {}
            }
        }
    }

    async fn run_shared_host_monitor(
        self: &Arc<Self>,
        monitor: &SharedHostMonitor,
    ) -> Result<(), Error> {
        let watch = async {
            let (ctx, _done) = CancelCtx::background().with_timeout(DEFAULT_RPC_TIMEOUT);
            let mut conn = self
                .connect_authed(&ctx, &monitor.incarnation.endpoint())
                .await?;
            pausepoint::at(pausepoints::PTY_HOST_WATCH_ALL).await;
            let watch_id = self.next_req_id("watch-all");
            conn.writer
                .request(&watch_id, "watch_all", "", &json!({}))
                .await?;
            let answer =
                tokio::time::timeout(WATCH_RESPONSE_TIMEOUT, conn.reader.response(&watch_id))
                    .await
                    .map_err(|_| {
                        Error::other(format!(
                            "watch_all handshake timed out after {}",
                            attn_rt::golang::duration_string(WATCH_RESPONSE_TIMEOUT)
                        ))
                    })??;
            accepted("", answer)?;
            Ok::<_, Error>((conn, watch_id))
        };
        let (mut conn, watch_id) = tokio::select! {
            biased;
            _ = monitor.stop.cancelled() => return Ok(()),
            watching = watch => watching?,
        };
        loop {
            let frame = tokio::select! {
                biased;
                _ = monitor.stop.cancelled() => return Ok(()),
                frame = conn.reader.next() => frame?,
            };
            if frame.kind == "evt" {
                self.handle_shared_lifecycle_event(&monitor.incarnation, frame)
                    .await;
                clock::process().receipt(&watch_id);
            }
        }
    }

    pub async fn close_shared_monitors(&self) {
        let monitors: Vec<_> = {
            let mut monitors = self.shared_monitors.lock();
            monitors.stopping = true;
            monitors
                .running
                .drain()
                .map(|(_, monitor)| monitor)
                .collect()
        };
        for monitor in monitors {
            monitor.stopping.store(true, Ordering::Relaxed);
            monitor.stop.cancel();
            monitor.done.cancelled().await;
        }
    }

    fn drop_monitor_if_unused_locked(
        &self,
        monitors: &mut SharedMonitors,
        monitor: &Arc<SharedHostMonitor>,
    ) -> bool {
        let current = monitors
            .running
            .get(&monitor.incarnation)
            .is_some_and(|current| Arc::ptr_eq(current, monitor));
        if monitors.stopping || monitor.stopping.load(Ordering::Relaxed) || !current {
            return true;
        }
        if !self.shared_host_sessions(&monitor.incarnation).is_empty() {
            return false;
        }
        monitor.stopping.store(true, Ordering::Relaxed);
        monitors.running.remove(&monitor.incarnation);
        true
    }

    fn shared_host_sessions(&self, inc: &HostIncarnation) -> Vec<Arc<WorkerSession>> {
        self.sessions
            .read()
            .values()
            .filter(|session| {
                session.socket_path == inc.socket_path && session.control_token == inc.control_token
            })
            .cloned()
            .collect()
    }

    async fn shared_host_likely_alive(
        &self,
        monitor: &SharedHostMonitor,
        sessions: &[Arc<WorkerSession>],
    ) -> Result<bool, Error> {
        if sessions
            .iter()
            .map(|session| session.worker_pid.load(Ordering::Relaxed))
            .any(|pid| pid > 0 && !pid_alive(pid))
        {
            return Ok(false);
        }
        let socket = monitor.incarnation.socket_path.clone();
        if let Err(err) = files::run(move |fs| fs.metadata(socket)).await {
            return if err.kind() == std::io::ErrorKind::NotFound {
                Ok(false)
            } else {
                Err(err.into())
            };
        }
        let (ctx, _done) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        self.shared_host_info(&ctx, &monitor.incarnation)
            .await
            .map(|_| true)
    }

    async fn handle_shared_lifecycle_event(&self, inc: &HostIncarnation, event: EventEnvelope) {
        let session = self.sessions.read().get(&event.session_id).cloned();
        let Some(session) = session.filter(|session| HostIncarnation::of(session) == *inc) else {
            return;
        };
        if self.event_of_run(&session, &event).await {
            self.handle_lifecycle_event(&session, event).await;
        }
    }

    async fn event_of_run(&self, session: &WorkerSession, event: &EventEnvelope) -> bool {
        if event.lifecycle_id.is_empty() && event.event == "exit" {
            return self.host_confirms_exit(session).await;
        }
        event.lifecycle_id.is_empty()
            || session.lifecycle_id.is_empty()
            || event.lifecycle_id == session.lifecycle_id
    }

    async fn host_confirms_exit(&self, session: &WorkerSession) -> bool {
        let (ctx, _done) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        match self.call_info(&ctx, session).await {
            Ok(info) => !info.running,
            Err(err) => !err.session_not_found(),
        }
    }

    async fn sync_shared_session_lifecycle(&self, session: &Arc<WorkerSession>) {
        let (ctx, _done) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        let Ok(info) = self.call_info(&ctx, session).await else {
            return;
        };
        if !self.holds(session) {
            return;
        }
        if !info.state.is_empty() {
            let event = EventEnvelope {
                event: "state_changed".into(),
                state: Some(info.state),
                state_source: Some(info.last_signal_source),
                state_observed_at: Some(info.last_signal_at),
                ..Default::default()
            };
            self.handle_lifecycle_event(session, event).await;
        }
        if !info.running {
            let event = EventEnvelope {
                event: "exit".into(),
                exit_code: Some(info.exit_code.unwrap_or(0)),
                exit_signal: info.exit_signal,
                ..Default::default()
            };
            self.handle_lifecycle_event(session, event).await;
        }
    }

    async fn notify_shared_host_lost(self: &Arc<Self>, inc: &HostIncarnation) {
        let sessions = self.shared_host_sessions(inc);
        self.close_shared_control(inc).await;
        for session in sessions {
            if std::mem::replace(&mut session.state.lock().eviction_started, true) {
                continue;
            }
            let backend = self.clone();
            self.tasks.go("evictLostSession", async move {
                backend.evict_lost_session(session).await
            });
        }
    }

    pub async fn spawn(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut opts: SpawnOptions,
    ) -> Result<(), Error> {
        let opts_given = opts.clone();
        files::run(move |fs| opts_given.validate(fs)).await?;
        if !validate_session_id(&opts.id) {
            return Err(Error::other(format!("invalid session id: {:?}", opts.id)));
        }
        if opts.cols == 0 {
            opts.cols = 80;
        }
        if opts.rows == 0 {
            opts.rows = 24;
        }
        self.require_launchable_host(ctx).await?;
        let logf = self.cfg.logf.clone();
        let (opts, prepared) = files::run(move |fs| {
            let prepared = pty_launch::prepare_launch(fs, &opts, &|line| logf(line));
            (opts, prepared)
        })
        .await;
        let prepared = prepared?;
        let mut params = json!({
            "session_id": opts.id,
            "agent": prepared.agent,
            "cwd": opts.cwd,
            "cols": opts.cols,
            "rows": opts.rows,
            "theme": opts.theme,
            "attempts": prepared.attempts,
        });
        for (key, value) in [("label", &opts.label), ("lifecycle_id", &opts.lifecycle_id)] {
            if !value.is_empty() {
                params[key] = json!(value);
            }
        }
        let (result, outcome) = self
            .spawn_on_shared_host(ctx, None, &opts.id, &opts.lifecycle_id, params)
            .await;
        let kept = match &outcome {
            Ok(()) => result.map(|result| result.attempt_index),
            Err(_) => None,
        };
        prepared.cleanup_except(kept).await;
        outcome
    }

    pub async fn require_launchable_host(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        if self.shared_artifact_ready() {
            return Ok(());
        }
        self.validate_shared_candidate(ctx, false)
            .await
            .map_err(|err| Error::SharedHostUnavailable(err.to_string()))
    }

    async fn spawn_on_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: Option<&Artifact>,
        session_id: &str,
        lifecycle_id: &str,
        params: Value,
    ) -> (Option<SpawnResult>, Result<(), Error>) {
        for attempt in 0.. {
            let host = match self.ensure_shared_host(ctx, artifact).await {
                Ok(host) => host,
                Err(err) => return (None, Err(err)),
            };
            let session = Arc::new(WorkerSession {
                session_id: session_id.to_string(),
                socket_path: PathBuf::from(&host.socket_path),
                registry_path: ptyhost::session_registry_path(
                    &self.cfg.data_root,
                    &self.cfg.daemon_instance_id,
                    session_id,
                ),
                control_token: host.control_token.clone(),
                worker_pid: AtomicI32::new(host.host_pid),
                lifecycle_id: lifecycle_id.to_string(),
                ..Default::default()
            });
            {
                let mut sessions = self.sessions.write();
                if sessions.contains_key(session_id) {
                    return (
                        None,
                        Err(Error::other(format!("session {session_id} already exists"))),
                    );
                }
                sessions.insert(session_id.to_string(), session.clone());
            }
            let (result, outcome) = self.spawn_and_commit(ctx, &host, &session, &params).await;
            let Err(err) = outcome else {
                self.start_shared_host_monitor(&session);
                let child = session.child_pid.load(Ordering::Relaxed);
                self.logf(format!("shared PTY host spawn ready: session={session_id} host_pid={} child_pid={child}", session.worker_pid.load(Ordering::Relaxed)));
                return (result, Ok(()));
            };
            self.sessions.write().remove(session_id);
            self.release_shared_incarnation_if_unused(&HostIncarnation::of(&session))
                .await;
            if result.is_some() || attempt > 0 || !is_retiring_shared_host(&err) {
                return (result, Err(err));
            }
            self.logf(format!(
                "shared PTY host {} retired before spawning {session_id}; starting another",
                host.socket_path
            ));
        }
        unreachable!("the second attempt returns")
    }

    async fn spawn_and_commit(
        &self,
        ctx: &CancelCtx,
        host: &HostRegistry,
        session: &WorkerSession,
        params: &Value,
    ) -> (Option<SpawnResult>, Result<(), Error>) {
        let inc = HostIncarnation::of_host(host);
        let (owner, result) = match self.open_spawn(ctx, &inc.endpoint(), params).await {
            Ok(spawned) => spawned,
            Err(err) => return (None, Err(err)),
        };
        session.worker_pid.store(result.host_pid, Ordering::Relaxed);
        session.child_pid.store(result.child_pid, Ordering::Relaxed);
        let committed = self
            .commit_shared_session(ctx, &inc, &session.session_id)
            .await;
        drop(owner);
        let outcome = committed.map_err(|err| match err {
            Error::SessionNotFound(_) => err,
            err => Error::other(format!("commit shared PTY session: {err}")),
        });
        (Some(result), outcome)
    }

    async fn open_spawn(
        &self,
        ctx: &CancelCtx,
        host: &WorkerSession,
        params: &Value,
    ) -> Result<(HostConn, SpawnResult), Error> {
        let (connect, _done) = with_default_rpc_timeout(ctx);
        let mut conn = self.connect_authed(&connect, host).await?;
        let answer = self.call_on(ctx, &mut conn, "", "spawn", params).await?;
        Ok((conn, decode("", answer, "spawn")?))
    }

    async fn commit_shared_session(
        &self,
        ctx: &CancelCtx,
        inc: &HostIncarnation,
        session_id: &str,
    ) -> Result<(), Error> {
        let params = json!({"session_id": session_id});
        match self
            .call_shared_host(ctx, inc, "commit", params.clone())
            .await
        {
            Ok(_) => Ok(()),
            Err(Error::SessionNotFound(_)) => Err(Error::SessionNotFound(session_id.to_string())),
            Err(_) => {
                let (confirm, _done) = ctx.without_cancel().with_timeout(DEFAULT_RPC_TIMEOUT);
                self.call_shared_host(&confirm, inc, "commit", params)
                    .await
                    .map(|_| ())
            }
        }
    }

    pub async fn ensure_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: Option<&Artifact>,
    ) -> Result<HostRegistry, Error> {
        let _host = self.host_lock.lock().await;
        let artifact = match artifact {
            Some(artifact) => artifact.clone(),
            None => self.launch_artifact().await?,
        };
        if let Some(host) = self.live_shared_host(ctx, &artifact.id).await {
            return Ok(host);
        }
        self.start_shared_host(ctx, &artifact).await
    }

    async fn live_shared_host(&self, ctx: &CancelCtx, artifact_id: &str) -> Option<HostRegistry> {
        for (path, entry) in ptyhost::read_registries::<HostRegistry>(ptyhost::host_registry_dir(
            &self.cfg.data_root,
            &self.cfg.daemon_instance_id,
        ))
        .await
        {
            let Ok(entry) = entry else { continue };
            if entry.artifact_id != artifact_id || self.validate_shared_host_entry(&entry).is_err()
            {
                continue;
            }
            if !pid_alive(entry.host_pid) {
                ptyhost::remove_files(vec![path, PathBuf::from(entry.socket_path)]).await;
                continue;
            }
            if self
                .shared_host_info(ctx, &HostIncarnation::of_host(&entry))
                .await
                .is_ok()
            {
                return Some(entry);
            }
        }
        None
    }

    async fn start_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: &Artifact,
    ) -> Result<HostRegistry, Error> {
        let not_launched = |err: Error| Error::HostNotLaunched(err.to_string());
        let (incarnation, socket_path) = self
            .new_shared_host_incarnation()
            .await
            .map_err(not_launched)?;
        let registry_path = ptyhost::host_registry_path(
            &self.cfg.data_root,
            &self.cfg.daemon_instance_id,
            &incarnation,
        );
        let token = random::hex(32);
        let log = self.open_host_log().await.map_err(not_launched)?;
        let log_err = log.try_clone().map_err(|err| not_launched(err.into()))?;
        let mut command = tokio::process::Command::new(&artifact.path);
        command
            .args([
                "--daemon-instance-id",
                &self.cfg.daemon_instance_id,
                "--generation",
                &artifact.id,
                "--socket-path",
            ])
            .arg(&socket_path)
            .arg("--registry-dir")
            .arg(self.registry_dir())
            .arg("--host-registry-path")
            .arg(&registry_path)
            .args(["--control-token", &token])
            .env("ATTN_PTY_HOST", "1")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_err);
        let mut child = process::spawn(SPAWN_READY_TIMEOUT, command)
            .await
            .map_err(|err| Error::Io(err.kind(), format!("start shared PTY host: {err}")))?;
        let pid = child.id().unwrap_or_default() as i32;
        self.logf(format!(
            "shared PTY host starting: artifact={} incarnation={incarnation} pid={pid}",
            artifact.id
        ));
        let (exited, mut exit) = tokio::sync::oneshot::channel();
        let (backend, stopping) = (self.clone(), self.tasks.done().clone());
        self.tasks.go("sharedHostExit", async move {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = stopping.cancelled() => return,
            };
            let failed = match status {
                Ok(status) if status.success() => None,
                Ok(status) => Some(status.to_string()),
                Err(err) => Some(err.to_string()),
            };
            if let Some(failed) = &failed {
                backend.logf(format!("shared PTY host exited: pid={pid} err={failed}"));
            }
            let _ = exited.send(failed);
        });

        let deadline = Instant::now() + SPAWN_READY_TIMEOUT;
        let mut last_err = Error::other("the host registry was never read");
        while Instant::now() < deadline {
            if let Some(err) = ctx.err() {
                stop_shared_host_pid(pid);
                return Err(err.into());
            }
            match ptyhost::read_registry::<HostRegistry>(&registry_path).await {
                Ok(entry) if entry.host_pid == pid && entry.control_token == token => {
                    if entry.artifact_id != artifact.id
                        || Path::new(&entry.socket_path) != socket_path
                        || self.validate_shared_host_entry(&entry).is_err()
                    {
                        stop_shared_host_pid(pid);
                        return Err(Error::other("shared PTY host registry identity mismatch"));
                    }
                    match self
                        .shared_host_info(ctx, &HostIncarnation::of_host(&entry))
                        .await
                    {
                        Ok(_) => return Ok(entry),
                        Err(err) => last_err = err,
                    }
                }
                Ok(_) => {}
                Err(err) => last_err = err,
            }
            tokio::select! {
                err = ctx.done() => {
                    stop_shared_host_pid(pid);
                    return Err(err.into());
                }
                failed = &mut exit => return Err(match failed {
                    Ok(Some(failed)) => Error::other(format!("shared PTY host exited before ready: {failed}: {last_err}")),
                    _ => Error::HostRetired,
                }),
                _ = tokio::time::sleep(SHARED_HOST_READY_POLL_INTERVAL) => {}
            }
        }
        stop_shared_host_pid(pid);
        Err(Error::HostNotReady(last_err.to_string()))
    }

    async fn open_host_log(&self) -> Result<File, Error> {
        let path = ptyhost::log_path(&self.cfg.data_root, &self.cfg.daemon_instance_id);
        files::run(move |fs| {
            if let Some(dir) = path.parent() {
                ptyhost::create_private_dir(fs, dir)?;
            }
            Ok(fs.open(
                OpenOptions::new().create(true).append(true).mode(0o600),
                path,
            )?)
        })
        .await
    }

    async fn new_shared_host_incarnation(&self) -> Result<(String, PathBuf), Error> {
        for _ in 0..4 {
            let incarnation = random::hex(8);
            let socket_path = ptyhost::socket_path(
                &self.cfg.data_root,
                &self.cfg.daemon_instance_id,
                &incarnation,
            )?;
            let socket = socket_path.clone();
            if files::run(move |fs| fs.symlink_metadata(socket))
                .await
                .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
            {
                return Ok((incarnation, socket_path));
            }
        }
        Err(Error::other("no free shared PTY host socket path"))
    }

    fn validate_shared_host_entry(&self, entry: &HostRegistry) -> Result<(), Error> {
        if entry.daemon_instance_id != self.cfg.daemon_instance_id {
            return Err(Error::other("shared PTY host registry identity mismatch"));
        }
        ptyhost::validate_socket_path(
            &self.cfg.data_root,
            &self.cfg.daemon_instance_id,
            Path::new(&entry.socket_path),
        )
    }

    pub async fn shared_host_info(
        &self,
        ctx: &CancelCtx,
        inc: &HostIncarnation,
    ) -> Result<HostInfoResult, Error> {
        let answer = self
            .call_shared_host(ctx, inc, "host_info", json!({}))
            .await?;
        decode("", answer, "host_info")
    }

    pub async fn call_shared_host(
        &self,
        ctx: &CancelCtx,
        inc: &HostIncarnation,
        method: &str,
        params: Value,
    ) -> Result<Frame, Error> {
        self.call_one_shot(ctx, &inc.endpoint(), method, params)
            .await
    }
}

async fn retire(control: &SharedHostControl) {
    let mut conn = control.conn.lock().await;
    control.retired.store(true, Ordering::Relaxed);
    *conn = None;
}

fn stop_shared_host_pid(pid: i32) {
    if pid > 0 {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

pub fn is_retiring_shared_host(err: &Error) -> bool {
    matches!(err, Error::HostRetired)
        || is_retryable_persistent_conn_error(err)
        || err.to_string().contains("host is shutting down")
}
