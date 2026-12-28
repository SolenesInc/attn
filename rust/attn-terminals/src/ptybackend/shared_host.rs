use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use attn_machine::run::start_error;
use attn_ptyhost::conn::{Conn, ConnError};
use attn_ptyhost::ptyhost::{
    self, Artifact, CommitParams, HostInfoResult, HostRegistry, SpawnParams, SpawnResult,
};
use attn_ptyhost::ptyworker::{self, EventEnvelope};
use attn_ptyhost::starting::Starting;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{clean, dir, mkdir_all};
use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, clock, golang, pausepoint, process, random};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::error::is_retiring_shared_host;
use super::link::{
    Answer, DEFAULT_RPC_TIMEOUT, Frame, Nothing, accepted, answer_to, next_frame,
    with_default_rpc_timeout,
};
use super::worker::{
    LIVENESS_RPC_TIMEOUT, Pids, Session, WorkerBackend, decode_shared, json_files, pid_alive, stat,
    validate_session_id,
};
use super::{Error, Kind, SpawnOptions};
use crate::pty::{self, Machine};

const MONITOR_RETRY_INTERVAL: Duration = Duration::from_secs(1);
const WATCH_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const UNREACHABLE_LIMIT: Duration = Duration::from_secs(30);
const SPAWN_READY_TIMEOUT: Duration = Duration::from_secs(45);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// One run of a host. Its token tells it from a later one at the same socket.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Incarnation {
    pub socket_path: String,
    control_token: String,
}

impl Incarnation {
    pub fn of(session: &Session) -> Incarnation {
        Incarnation {
            socket_path: clean(&session.socket_path),
            control_token: session.control_token.clone(),
        }
    }

    pub fn of_host(host: &HostRegistry) -> Incarnation {
        Incarnation {
            socket_path: clean(&host.socket_path),
            control_token: host.control_token.clone(),
        }
    }

    pub fn endpoint(&self) -> Session {
        Session {
            socket_path: self.socket_path.clone(),
            control_token: self.control_token.clone(),
            ..Session::default()
        }
    }
}

/// The connection to a host that input, sizes and themes share, so they arrive in the order they were given.
#[derive(Default)]
pub(super) struct Control {
    retired: bool,
    conn: Option<Conn>,
}

pub(super) type Controls = Mutex<HashMap<Incarnation, Arc<tokio::sync::Mutex<Control>>>>;

pub(super) struct Monitor {
    incarnation: Incarnation,
    stop: CancellationToken,
    done: CancellationToken,
}

#[derive(Default)]
pub(super) struct Watched {
    stopping: bool,
    by_host: HashMap<Incarnation, Arc<Monitor>>,
}

pub(super) type Monitors = Mutex<Watched>;

struct HostLaunch {
    log: File,
    incarnation: String,
    socket_path: String,
    registry_path: String,
    token: String,
}

impl WorkerBackend {
    /// Answers whether the call was sent a second time, and what the host said.
    pub(super) async fn call_persistent(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        method: &str,
        params: &impl Serialize,
    ) -> Result<(bool, Answer), Error> {
        let (ctx, _limit) = with_default_rpc_timeout(ctx);
        let host = Incarnation::of(session);
        let mut control = self.lock_control(&host).await;
        let host = host.endpoint();
        let mut retried = false;
        loop {
            let mut conn = match control.conn.take() {
                Some(conn) => conn,
                None => self.connect(&ctx, &host).await?,
            };
            let call = self.exchange(&mut conn, ctx.deadline(), &host, &session.id, method);
            match call.with(params).await {
                Ok(answer) => {
                    control.conn = Some(conn);
                    return Ok((retried, accepted(&session.id, answer)?));
                }
                Err(ConnError::Send(..)) if !retried && ctx.err().is_none() => retried = true,
                Err(err) => return Err(err.into()),
            }
        }
    }

    async fn lock_control(&self, host: &Incarnation) -> OwnedMutexGuard<Control> {
        loop {
            let control = {
                let mut controls = self.controls.lock();
                controls.entry(host.clone()).or_default().clone()
            };
            let control = control.lock_owned().await;
            if !control.retired {
                return control;
            }
        }
    }

    pub(super) async fn close_control(&self, host: &Incarnation) {
        let control = self.controls.lock().remove(host);
        if let Some(control) = control {
            retire(&control).await;
        }
    }

    pub(super) async fn close_controls(&self) {
        let controls = std::mem::take(&mut *self.controls.lock());
        for control in controls.into_values() {
            retire(&control).await;
        }
    }

    pub(super) async fn release_incarnation_if_unused(&self, host: &Incarnation) {
        if !self.sessions_on(host).is_empty() {
            return;
        }
        self.close_control(host).await;
        let monitor = {
            let mut watched = self.monitors.lock();
            let monitor = watched.by_host.get(host).cloned();
            monitor.filter(|monitor| self.drop_monitor_if_unused(&mut watched, monitor))
        };
        if let Some(monitor) = monitor {
            monitor.stop.cancel();
        }
    }

    pub(super) fn start_monitor(self: &Arc<Self>, session: &Arc<Session>) {
        let host = Incarnation::of(session);
        let mut watched = self.monitors.lock();
        if watched.stopping {
            return;
        }
        let backend = self.clone();
        if watched.by_host.contains_key(&host) {
            let session = session.clone();
            self.tasks.go("ptySync", async move {
                backend.sync_session_lifecycle(&session).await;
            });
            return;
        }
        let monitor = Arc::new(Monitor {
            incarnation: host.clone(),
            stop: CancellationToken::new(),
            done: CancellationToken::new(),
        });
        watched.by_host.insert(host, monitor.clone());
        let done = monitor.done.clone().drop_guard();
        self.tasks.go("ptyHostMonitor", async move {
            let _done = done;
            backend.watch_host(&monitor).await;
            let mut watched = backend.monitors.lock();
            if is_watching(&watched, &monitor) {
                watched.by_host.remove(&monitor.incarnation);
            }
        });
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a process")]
    async fn watch_host(self: &Arc<Self>, monitor: &Arc<Monitor>) {
        let host = &monitor.incarnation;
        let socket = &host.socket_path;
        let mut unreachable_since: Option<Instant> = None;
        loop {
            let Err(err) = self.follow_host(monitor).await else {
                return;
            };
            if self.drop_monitor_if_unused(&mut self.monitors.lock(), monitor) {
                return;
            }
            self.logf(format!(
                "shared PTY host lifecycle stream disconnected at {socket}: {err}"
            ));
            match self.host_likely_alive(host).await {
                Ok(false) => return self.host_lost(host).await,
                Ok(true) => unreachable_since = None,
                Err(err) => {
                    let since = *unreachable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= UNREACHABLE_LIMIT {
                        self.logf(format!(
                            "shared PTY host remained unreachable at {socket}: {err}"
                        ));
                        return self.host_lost(host).await;
                    }
                }
            }
            tokio::select! {
                biased;
                () = monitor.stop.cancelled() => return,
                () = tokio::time::sleep(MONITOR_RETRY_INTERVAL) => {}
            }
        }
    }

    /// Hands on what the host tells about its terminals. Told to stop, it ends without an error, after the event at hand.
    async fn follow_host(&self, monitor: &Monitor) -> Result<(), Error> {
        let stop = &monitor.stop;
        let Some(watching) = stop.run_until_cancelled(self.watch_all(monitor)).await else {
            return Ok(());
        };
        let (mut conn, request) = watching?;
        while let Some(frame) = stop.run_until_cancelled(next_frame(&mut conn.from)).await {
            if let Frame::Event(event) = frame? {
                self.host_event(&monitor.incarnation, *event).await;
                clock::process().receipt(&request);
            }
        }
        Ok(())
    }

    async fn watch_all(&self, monitor: &Monitor) -> Result<(Conn, String), Error> {
        let endpoint = monitor.incarnation.endpoint();
        let mut conn = self.connect(&CancelCtx::background(), &endpoint).await?;
        pausepoint::at("pty-host-watch-all").await;
        let request = self.next_req_id("watch-all");
        let method = ptyhost::METHOD_WATCH_ALL;
        conn.to.send(&request, method, "", &Nothing {}).await?;
        let answer = answer_to(&mut conn.from, &request);
        #[expect(
            clippy::disallowed_methods,
            reason = "it limits an answer over a socket"
        )]
        let answer = tokio::time::timeout(WATCH_RESPONSE_TIMEOUT, answer).await;
        let answer = answer.map_err(|_| {
            let limit = golang::duration_string(WATCH_RESPONSE_TIMEOUT);
            Error::new(format!("watch_all handshake timed out after {limit}"))
        })??;
        accepted("", answer)?;
        Ok((conn, request))
    }

    pub(super) async fn close_monitors(&self) {
        let monitors = {
            let mut watched = self.monitors.lock();
            watched.stopping = true;
            std::mem::take(&mut watched.by_host)
        };
        for monitor in monitors.into_values() {
            monitor.stop.cancel();
            monitor.done.cancelled().await;
        }
    }

    /// True also for one that something else has dropped.
    fn drop_monitor_if_unused(&self, watched: &mut Watched, monitor: &Arc<Monitor>) -> bool {
        if watched.stopping || !is_watching(watched, monitor) {
            return true;
        }
        if !self.sessions_on(&monitor.incarnation).is_empty() {
            return false;
        }
        watched.by_host.remove(&monitor.incarnation);
        true
    }

    fn sessions_on(&self, host: &Incarnation) -> Vec<Arc<Session>> {
        let sessions = self.sessions.read();
        let sessions = sessions.values();
        sessions
            .filter(|session| Incarnation::of(session) == *host)
            .cloned()
            .collect()
    }

    /// An error means that nobody can tell: the process runs and its socket is there, and it does not answer.
    async fn host_likely_alive(&self, host: &Incarnation) -> Result<bool, Error> {
        let sessions = self.sessions_on(host);
        let mut pids = sessions.iter().map(|session| session.pids.lock().worker);
        if pids.any(|pid| pid > 0 && !pid_alive(pid)) {
            return Ok(false);
        }
        if let Err(err) = stat(&host.socket_path).await {
            return match err.is(Kind::FileMissing) {
                true => Ok(false),
                false => Err(err),
            };
        }
        let (ctx, _limit) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        self.host_info(&ctx, host).await.map(|_| true)
    }

    async fn host_event(&self, host: &Incarnation, event: EventEnvelope) {
        let session = self.sessions.read().get(&event.session_id).cloned();
        let Some(session) = session.filter(|session| Incarnation::of(session) == *host) else {
            return;
        };
        if self.is_of_this_run(&session, &event).await {
            let mut state_told = session.state_told.lock().await;
            *state_told |= event.event == ptyworker::EVENT_STATE_CHANGED;
            self.handle_lifecycle_event(&session, event).await;
        }
    }

    async fn is_of_this_run(&self, session: &Session, event: &EventEnvelope) -> bool {
        let (told, known) = (&event.lifecycle_id, &session.lifecycle_id);
        if told.is_empty() && event.event == ptyworker::EVENT_EXIT {
            return self.host_confirms_exit(session).await;
        }
        told.is_empty() || known.is_empty() || told == known
    }

    async fn host_confirms_exit(&self, session: &Session) -> bool {
        let (ctx, _limit) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        match self.info(&ctx, session).await {
            Ok(info) => !info.running,
            Err(err) => !err.is(Kind::SessionNotFound),
        }
    }

    /// Tells what a terminal did before the monitor of its host could have heard of it.
    async fn sync_session_lifecycle(&self, session: &Arc<Session>) {
        let (ctx, _limit) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        let Ok(info) = self.info(&ctx, session).await else {
            return;
        };
        pausepoint::at("terminal-state-read").await;
        if !self.is_current(session) {
            return;
        }
        if !info.state.is_empty() {
            let seen = EventEnvelope {
                event: ptyworker::EVENT_STATE_CHANGED.into(),
                state: Some(info.state),
                state_detail: Some(info.last_signal_detail),
                state_source: Some(info.last_signal_source),
                state_observed_at: Some(info.last_signal_at),
                ..EventEnvelope::default()
            };
            let state_told = session.state_told.lock().await;
            if !*state_told {
                self.handle_lifecycle_event(session, seen).await;
            }
        }
        if !info.running {
            let signal = info.exit_signal.unwrap_or_default();
            self.report_exit(session, info.exit_code.unwrap_or(0), &signal);
        }
    }

    async fn host_lost(self: &Arc<Self>, host: &Incarnation) {
        let sessions = self.sessions_on(host);
        self.close_control(host).await;
        for session in sessions {
            let started = std::mem::replace(&mut session.state.lock().eviction_started, true);
            if !started {
                let evict = self.clone().evict_lost_session(session);
                self.tasks.go("ptyEvict", evict);
            }
        }
    }

    /// Await it to its end. A caller that leaves midway can leave the terminal's id taken.
    pub async fn spawn(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut opts: SpawnOptions,
    ) -> Result<(), Error> {
        if opts.cols == 0 {
            opts.cols = 80;
        }
        if opts.rows == 0 {
            opts.rows = 24;
        }
        let opts = files::outside(move |fs| {
            opts.validate(fs)?;
            validate_session_id(&opts.id)?;
            Ok::<_, Error>(opts)
        })
        .await?;
        self.require_launchable_host(ctx).await?;

        let (logf, known) = (self.cfg.logf.clone(), self.cfg.known_agent);
        let launch = opts.pty();
        let prepared = files::outside(move |fs| {
            let machine = Machine::this(fs);
            pty::prepare_launch(fs, &machine, &launch, known, |line| logf(line))
        });
        let mut prepared = prepared.await.map_err(Error::new)?;
        let params = SpawnParams {
            session_id: opts.id,
            agent: prepared.agent.clone(),
            cwd: opts.cwd,
            label: opts.label,
            lifecycle_id: opts.lifecycle_id,
            title_signals: opts.title_signals,
            cols: opts.cols,
            rows: opts.rows,
            theme: opts.theme,
            attempts: prepared.attempts.clone(),
            yolo_mode: opts.yolo_mode,
            approval_route: opts.approval_route,
            executable: opts.executable,
            claude_executable: opts.claude_executable,
            codex_executable: opts.codex_executable,
            model: opts.model.into(),
            effort: opts.effort,
            unattended_launch: opts.unattended_launch,
        };
        let started = self.spawn_on_shared_host(ctx, &params).await?;
        if let Ok(attempt) = usize::try_from(started.attempt_index) {
            prepared.keep(attempt);
        }
        Ok(())
    }

    pub async fn require_launchable_host(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        if self.shared_artifact_ready() {
            return Ok(());
        }
        let checked = self.validate_shared_candidate(ctx, false).await;
        checked.map_err(|err| err.and_so(Kind::HostUnavailable))
    }

    async fn spawn_on_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        params: &SpawnParams,
    ) -> Result<SpawnResult, Error> {
        let id = &params.session_id;
        let mut retried = false;
        loop {
            let host = self.ensure_shared_host(ctx, None).await?;
            let session = Arc::new(Session {
                id: id.clone(),
                socket_path: host.socket_path.clone(),
                registry_path: self.session_registry_path(id),
                control_token: host.control_token.clone(),
                lifecycle_id: params.lifecycle_id.clone(),
                pids: Mutex::new(Pids {
                    worker: host.host_pid,
                    child: 0,
                }),
                ..Session::default()
            });
            {
                let mut sessions = self.sessions.write();
                if sessions.contains_key(id) {
                    return Err(Error::new(format!("session {id} already exists")));
                }
                sessions.insert(id.clone(), session.clone());
            }
            let failed = match self.spawn_and_commit(ctx, &host, &session, params).await {
                Ok(started) => {
                    self.start_monitor(&session);
                    self.logf(format!(
                        "shared PTY host spawn ready: session={id} host_pid={} child_pid={}",
                        started.host_pid, started.child_pid
                    ));
                    return Ok(started);
                }
                Err(failed) => failed,
            };
            self.drop_session(&session);
            self.release_incarnation_if_unused(&Incarnation::of(&session))
                .await;
            match failed {
                NotSpawned::Unstarted(err) if !retried && is_retiring_shared_host(&err) => {
                    self.logf(format!(
                        "shared PTY host {} retired before spawning {id}; starting another",
                        host.socket_path
                    ));
                    retried = true;
                }
                NotSpawned::Unstarted(err) | NotSpawned::Uncommitted(err) => return Err(err),
            }
        }
    }

    async fn spawn_and_commit(
        &self,
        ctx: &CancelCtx,
        host: &HostRegistry,
        session: &Session,
        params: &SpawnParams,
    ) -> Result<SpawnResult, NotSpawned> {
        let host = Incarnation::of_host(host);
        let spawned = self.open_spawn(ctx, &host, params).await;
        let (_owner, started) = spawned.map_err(NotSpawned::Unstarted)?;
        *session.pids.lock() = Pids {
            worker: started.host_pid,
            child: started.child_pid,
        };
        let committed = self.commit_session(ctx, &host, &session.id).await;
        committed
            .map_err(|err| NotSpawned::Uncommitted(err.within("commit shared PTY session")))?;
        Ok(started)
    }

    /// Hanging up before the commit takes the terminal back, so a cancelled context hangs up.
    async fn open_spawn(
        &self,
        ctx: &CancelCtx,
        host: &Incarnation,
        params: &SpawnParams,
    ) -> Result<(Conn, SpawnResult), Error> {
        let endpoint = host.endpoint();
        let mut conn = {
            let (greeting, _limit) = with_default_rpc_timeout(ctx);
            self.connect(&greeting, &endpoint).await?
        };
        let method = ptyhost::METHOD_SPAWN;
        let call = self.exchange(&mut conn, ctx.deadline(), &endpoint, "", method);
        let answer = ctx.wait(call.with(params)).await??;
        let started = decode_shared(&accepted("", answer)?, method)?;
        Ok((conn, started))
    }

    pub(super) async fn commit_session(
        &self,
        ctx: &CancelCtx,
        host: &Incarnation,
        session_id: &str,
    ) -> Result<(), Error> {
        let params = CommitParams {
            session_id: session_id.into(),
        };
        let method = ptyhost::METHOD_COMMIT;
        match self.call(ctx, &host.endpoint(), method, &params).await {
            Ok(_) => Ok(()),
            Err(err) if err.is(Kind::SessionNotFound) => Err(err),
            Err(_) => {
                let (ctx, _limit) = ctx.without_cancel().with_timeout(DEFAULT_RPC_TIMEOUT);
                let confirmed = self.call(&ctx, &host.endpoint(), method, &params).await;
                confirmed.map(drop)
            }
        }
    }

    pub(super) async fn ensure_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: Option<&Artifact>,
    ) -> Result<HostRegistry, Error> {
        let _host = self.host.lock().await;
        let artifact = match artifact {
            Some(artifact) => artifact.clone(),
            None => self.launch_artifact_now().await?,
        };
        if let Some(host) = self.live_shared_host(ctx, &artifact.id).await {
            return Ok(host);
        }
        self.start_shared_host(ctx, &artifact).await
    }

    async fn live_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact_id: &str,
    ) -> Option<HostRegistry> {
        let (backend, wanted) = (self.clone(), artifact_id.to_string());
        let running = files::run(move |fs| {
            let mut running = Vec::new();
            for (path, entry) in backend.host_registries(fs) {
                if entry.artifact_id != wanted || backend.validate_host(&entry).is_err() {
                    continue;
                }
                if pid_alive(entry.host_pid) {
                    running.push(entry);
                } else {
                    let _ = fs.remove_file(path);
                    let _ = fs.remove_file(&entry.socket_path);
                }
            }
            running
        });
        for host in running.await {
            if self
                .host_info(ctx, &Incarnation::of_host(&host))
                .await
                .is_ok()
            {
                return Some(host);
            }
        }
        None
    }

    pub(super) fn host_registries(&self, fs: &Fs) -> Vec<(String, HostRegistry)> {
        let dir = ptyhost::host_registry_dir(&self.cfg.data_root, &self.cfg.daemon_instance_id);
        let paths = json_files(fs, &dir, "").into_iter();
        paths
            .filter_map(|path| {
                let entry = ptyhost::read_host_registry(fs, &path).ok()?;
                Some((path, entry))
            })
            .collect()
    }

    fn prepare_host_launch(&self, fs: &Fs) -> Result<HostLaunch, Error> {
        let (data_root, instance) = (&self.cfg.data_root, &self.cfg.daemon_instance_id);
        let (incarnation, socket_path) = self.new_incarnation(fs)?;
        let log_path = ptyhost::log_path(data_root, instance);
        mkdir_all(fs, &dir(&log_path), 0o700).map_err(Error::from)?;
        let mut how = OpenOptions::new();
        how.create(true).append(true).mode(0o600);
        let log = fs.open(&how, &log_path).map_err(|err| {
            let err = Error::from(PathError::new("open", &log_path, err));
            err.within("open shared PTY host log")
        })?;
        Ok(HostLaunch {
            log,
            registry_path: ptyhost::host_registry_path(data_root, instance, &incarnation),
            incarnation,
            socket_path,
            token: random::hex(32),
        })
    }

    /// Call it with `host` held. The host it starts outlives the daemon.
    pub(super) async fn start_shared_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: &Artifact,
    ) -> Result<HostRegistry, Error> {
        let backend = self.clone();
        let launch = files::run(move |fs| backend.prepare_host_launch(fs)).await;
        let launch = launch.map_err(|err| err.and_so(Kind::HostNotLaunched))?;
        let mut starting = self.start_host_process(artifact, &launch).await?;
        let pid = starting.pid().unwrap_or_default();
        self.logf(format!(
            "shared PTY host starting: artifact={} incarnation={} pid={pid}",
            artifact.id, launch.incarnation
        ));
        let ready = self.host_ready(ctx, artifact, &launch, &mut starting);
        let host = ready.await?;
        let logf = self.cfg.logf.clone();
        starting.leave_running(&self.tasks, "ptyHostExit", move |why| {
            if !why.is_empty() {
                logf(host_exited(pid, &why));
            }
        });
        Ok(host)
    }

    async fn start_host_process(
        &self,
        artifact: &Artifact,
        launch: &HostLaunch,
    ) -> Result<Starting, Error> {
        let (data_root, instance) = (&self.cfg.data_root, &self.cfg.daemon_instance_id);
        let registry_dir = ptyhost::registry_dir(data_root, instance);
        let mut command = process::command(&artifact.path);
        for (flag, value) in [
            ("--daemon-instance-id", instance),
            ("--generation", &artifact.id),
            ("--socket-path", &launch.socket_path),
            ("--registry-dir", &registry_dir),
            ("--host-registry-path", &launch.registry_path),
            ("--control-token", &launch.token),
        ] {
            command.args([flag, value]);
        }
        let failed = |err: std::io::Error| {
            let text = start_error(&artifact.path, &err);
            let err = Error::from(PathError::from(err)).reworded(text);
            err.within("start shared PTY host")
        };
        let (out, err) = (launch.log.try_clone(), launch.log.try_clone());
        command
            .stdin(Stdio::null())
            .stdout(out.map_err(failed)?)
            .stderr(err.map_err(failed)?)
            .env("ATTN_PTY_HOST", "1");
        let started = process::spawn(SPAWN_READY_TIMEOUT, command).await;
        let child = started.map_err(|err| match err.kind() {
            std::io::ErrorKind::TimedOut => failed(err).and_so(Kind::HostNotLaunched),
            _ => failed(err),
        })?;
        Ok(Starting::new(child))
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a process")]
    async fn host_ready(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        artifact: &Artifact,
        launch: &HostLaunch,
        starting: &mut Starting,
    ) -> Result<HostRegistry, Error> {
        let pid = starting.pid();
        let stopped = self.tasks.done().clone();
        let deadline = Instant::now() + SPAWN_READY_TIMEOUT;
        let mut last: Option<Error> = None;
        while Instant::now() < deadline {
            if let Some(why) = ctx.err() {
                return Err(why.into());
            }
            let path = launch.registry_path.clone();
            let read = files::run(move |fs| ptyhost::read_host_registry(fs, &path)).await;
            match read {
                Ok(host) if Some(host.host_pid) == pid && host.control_token == launch.token => {
                    if host.artifact_id != artifact.id
                        || clean(&host.socket_path) != clean(&launch.socket_path)
                        || self.validate_host(&host).is_err()
                    {
                        return Err(identity_mismatch());
                    }
                    match self.host_info(ctx, &Incarnation::of_host(&host)).await {
                        Ok(_) => return Ok(host),
                        Err(err) => last = Some(err),
                    }
                }
                Ok(_) => {}
                Err(err) => last = Some(err.into()),
            }
            tokio::select! {
                biased;
                why = ctx.done() => return Err(why.into()),
                () = stopped.cancelled() => return Err(Error::of(Kind::Canceled)),
                why = starting.ended() => {
                    if why.is_empty() {
                        return Err(Error::of(Kind::HostRetired));
                    }
                    self.logf(host_exited(pid.unwrap_or_default(), &why));
                    let last = last.map_or("<nil>".into(), |err| err.to_string());
                    let text = format!("shared PTY host exited before ready: {why}: {last}");
                    return Err(Error::new(text));
                }
                () = tokio::time::sleep(READY_POLL_INTERVAL) => {}
            }
        }
        let last = last.unwrap_or_else(|| Error::new("it recorded another process"));
        Err(last.and_so(Kind::HostNotReady))
    }

    fn new_incarnation(&self, fs: &Fs) -> Result<(String, String), Error> {
        for _ in 0..4 {
            let incarnation = random::hex(8);
            let (data_root, instance) = (&self.cfg.data_root, &self.cfg.daemon_instance_id);
            let socket = ptyhost::socket_path(data_root, instance, &incarnation);
            let socket = socket.map_err(Error::new)?;
            let found = fs.symlink_metadata(&socket);
            if found.is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound) {
                return Ok((incarnation, socket));
            }
        }
        Err(Error::new("no free shared PTY host socket path"))
    }

    fn validate_host(&self, host: &HostRegistry) -> Result<(), Error> {
        let (data_root, instance) = (&self.cfg.data_root, &self.cfg.daemon_instance_id);
        if host.daemon_instance_id != *instance {
            return Err(identity_mismatch());
        }
        ptyhost::validate_socket_path(data_root, instance, &host.socket_path).map_err(Error::new)
    }

    pub(super) async fn host_info(
        &self,
        ctx: &CancelCtx,
        host: &Incarnation,
    ) -> Result<HostInfoResult, Error> {
        let method = ptyhost::METHOD_HOST_INFO;
        let answer = self
            .call(ctx, &host.endpoint(), method, &Nothing {})
            .await?;
        decode_shared(&answer, method)
    }
}

enum NotSpawned {
    Unstarted(Error),
    /// The host started the program, so another attempt would run it twice.
    Uncommitted(Error),
}

fn host_exited(pid: i32, why: &str) -> String {
    format!("shared PTY host exited: pid={pid} err={why}")
}

fn identity_mismatch() -> Error {
    Error::new("shared PTY host registry identity mismatch")
}

fn is_watching(watched: &Watched, monitor: &Arc<Monitor>) -> bool {
    let current = watched.by_host.get(&monitor.incarnation);
    current.is_some_and(|current| Arc::ptr_eq(current, monitor))
}

async fn retire(control: &tokio::sync::Mutex<Control>) {
    *control.lock().await = Control {
        retired: true,
        conn: None,
    };
}
