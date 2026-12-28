use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::{config::trimmed_env, launchenv::first_executable_path};
use attn_ptyhost::ptyhost;
use attn_ptyhost::ptyworker::{
    self, AttachParams, AttachResult, EventEnvelope, InfoResult, InputParams, KittyImageParams,
    ReadTextParams, RegistryEntry, ResizeParams, ScreenSnapshotResult, SignalParams,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{self, base, clean, dir, join};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{parse_rfc3339, quote};
use attn_rt::{CancelCtx, Lifetime, clock, pausepoint};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use super::error::is_transient_recovery_error;
use super::link::{
    DEFAULT_RPC_TIMEOUT, Frame, Nothing, accepted, decode, kitty_image, next_frame, observation,
    output_event, rpc_error, with_default_rpc_timeout, with_rpc_timeout, within,
};
use super::shared_host::{Controls, Incarnation, Monitors};
use super::shared_host_artifacts::Artifacts;
use super::shared_host_handover::Handovers;
use super::{
    AttachInfo, AttachOptions, Error, ExitInfo, Hooks, Kind, OutputEvent, RUNTIME_LOST_SIGNAL,
    RecoveryReport, ResizeResult, SessionInfo, SessionLaunchParams, Stream, WorkerBackendConfig,
};
use crate::pty::{
    KittyImage, Observation, ReadTextInfo, ScreenSnapshotInfo, TerminalTheme, ViewportSnapshot,
    WaitBlockParams, WaitBlockResult,
};

const KILL_RPC_TIMEOUT: Duration = ptyworker::TEARDOWN_RPC_TIMEOUT;
pub(super) const LIVENESS_RPC_TIMEOUT: Duration = Duration::from_secs(2);
const RECOVERY_ATTEMPTS: u32 = 3;
const RECOVERY_ATTEMPT_LIMIT: Duration = Duration::from_secs(2);
const RECOVERY_BACKOFF: Duration = Duration::from_millis(100);
const EVENTS_BEFORE_ATTACH: usize = 8;
const REMOVED_RUNTIME_EXIT_CODE: i32 = 128 + libc::SIGTERM;

#[derive(Clone, Copy, Default)]
pub(super) struct Pids {
    pub worker: i32,
    pub child: i32,
}

#[derive(Default)]
pub(super) struct State {
    exit: Option<ExitInfo>,
    pub eviction_started: bool,
    /// None until the host has said what it serves.
    pub snapshot_format: Option<String>,
}

/// A terminal that a host holds. One without an id stands for the host itself.
#[derive(Default)]
pub(super) struct Session {
    pub id: String,
    pub socket_path: String,
    pub registry_path: String,
    pub control_token: String,
    pub lifecycle_id: String,
    pub pids: Mutex<Pids>,
    pub state: Mutex<State>,
    /// Whether the host's monitor has told of a state, which is newer than any read before it. Held while one is handed on.
    pub state_told: tokio::sync::Mutex<bool>,
    /// Held over the call that ends the terminal, so two of them take turns.
    pub ending: tokio::sync::Mutex<()>,
}

impl Session {
    fn recorded(entry: RegistryEntry, socket_path: String, registry_path: String) -> Session {
        Session {
            id: entry.session_id,
            socket_path,
            registry_path,
            control_token: entry.control_token,
            pids: Mutex::new(Pids {
                worker: entry.worker_pid,
                child: entry.child_pid,
            }),
            ..Session::default()
        }
    }
}

/// The terminals of one daemon, all on hosts that they share.
pub struct WorkerBackend {
    pub(super) cfg: WorkerBackendConfig,
    pub(super) tasks: Lifetime,
    pub(super) sessions: RwLock<HashMap<String, Arc<Session>>>,
    hooks: OnceLock<Arc<dyn Hooks>>,
    requests: AtomicU64,
    /// Held while a host is looked for, started or rehearsed on, so that one build gets one host.
    pub(super) host: tokio::sync::Mutex<()>,
    pub(super) controls: Controls,
    pub(super) monitors: Monitors,
    pub(super) artifacts: Artifacts,
    pub(super) handovers: Handovers,
}

impl WorkerBackend {
    /// Call it on a runtime thread.
    pub async fn new_shared_host(
        mut cfg: WorkerBackendConfig,
    ) -> Result<Arc<WorkerBackend>, String> {
        if cfg.data_root.trim().is_empty() {
            return Err("missing data root".into());
        }
        if cfg.daemon_instance_id.trim().is_empty() {
            return Err("missing daemon instance id".into());
        }
        let (cfg, artifacts) = files::run(move |fs| {
            if cfg.binary_path.trim().is_empty() {
                cfg.binary_path = shared_host_binary(fs);
            }
            let artifacts = Artifacts::load(fs, &cfg);
            let root = ptyhost::root(&cfg.data_root, &cfg.daemon_instance_id);
            for (name, what) in [
                ("registry", "registry"),
                ("sock", "socket"),
                ("quarantine", "quarantine"),
                ("log", "log"),
            ] {
                filepath::mkdir_all(fs, &join(&[&root, name]), 0o700)
                    .map_err(|err| format!("create worker {what} dir: {err}"))?;
            }
            Ok::<_, String>((cfg, artifacts))
        })
        .await?;
        Ok(Arc::new(WorkerBackend {
            cfg,
            tasks: Lifetime::new(),
            sessions: RwLock::default(),
            hooks: OnceLock::new(),
            requests: AtomicU64::new(0),
            host: tokio::sync::Mutex::default(),
            controls: Controls::default(),
            monitors: Monitors::default(),
            artifacts,
            handovers: Handovers::default(),
        }))
    }

    /// Set once, before the first terminal is recovered or started.
    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        let _ = self.hooks.set(hooks);
    }

    pub(super) fn hooks(&self) -> Option<&Arc<dyn Hooks>> {
        self.hooks.get()
    }

    pub(super) fn logf(&self, line: String) {
        (self.cfg.logf)(line);
    }

    pub(super) fn next_req_id(&self, prefix: &str) -> String {
        let count = self.requests.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{prefix}-{count}")
    }

    pub(super) fn registry_dir(&self) -> String {
        ptyhost::registry_dir(&self.cfg.data_root, &self.cfg.daemon_instance_id)
    }

    pub(super) fn session_registry_path(&self, id: &str) -> String {
        ptyhost::session_registry_path(&self.cfg.data_root, &self.cfg.daemon_instance_id, id)
    }

    pub(super) async fn report_terminal_build(&self, session: &Session) {
        if let Some(hooks) = self.hooks() {
            hooks.on_terminal_build(session.id.clone()).await;
        }
    }

    pub(super) fn report_exit(&self, session: &Session, exit_code: i32, signal: &str) {
        let info = ExitInfo {
            id: session.id.clone(),
            exit_code,
            signal: signal.into(),
            lifecycle_id: session.lifecycle_id.clone(),
        };
        {
            let mut state = session.state.lock();
            if state.exit.is_some() {
                return;
            }
            state.exit = Some(info.clone());
        }
        if let Some(hooks) = self.hooks().cloned() {
            let held = clock::process().hold();
            self.tasks.go("ptyExit", async move {
                let _held = held;
                hooks.on_exit(info).await;
            });
        }
    }

    pub async fn probe(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        match self.validate_shared_candidate(ctx, true).await {
            Err(err) if self.shared_artifact_ready() => {
                self.logf(format!(
                    "shared PTY host keeps its last-known-good artifact: {err}"
                ));
                Ok(())
            }
            checked => checked,
        }
    }

    pub async fn attach(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        subscriber_id: &str,
        opts: AttachOptions,
    ) -> Result<(AttachInfo, Stream, mpsc::Receiver<OutputEvent>), Error> {
        let session = self.session(id).await?;
        self.attach_session(ctx, &session, subscriber_id, opts)
            .await
    }

    pub(super) async fn attach_session(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        subscriber_id: &str,
        opts: AttachOptions,
    ) -> Result<(AttachInfo, Stream, mpsc::Receiver<OutputEvent>), Error> {
        let (ctx, _limit) = with_default_rpc_timeout(ctx);
        let mut conn = self.connect(&ctx, session).await?;
        let params = AttachParams {
            subscriber_id: subscriber_id.into(),
            omit_replay: opts.omit_replay,
        };
        let request = self.next_req_id("attach");
        let mut before = Vec::new();
        let answer = within(ctx.deadline(), &session.socket_path, async {
            let method = ptyworker::METHOD_ATTACH;
            conn.to.send(&request, method, "", &params).await?;
            loop {
                match next_frame(&mut conn.from).await? {
                    Frame::Response(answer) if answer.id == request => return Ok(answer),
                    Frame::Response(_) => {}
                    Frame::Event(event) => {
                        if let Some(event) = output_event(*event) {
                            if before.len() == EVENTS_BEFORE_ATTACH {
                                before.remove(0);
                            }
                            before.push(event);
                        }
                    }
                }
            }
        })
        .await?;
        let answer = accepted(&session.id, answer)?;
        let attached: AttachResult =
            decode(&answer).map_err(|err| err.within("decode attach result"))?;
        let (stream, events) = Stream::start(
            &self.tasks,
            self.cfg.logf.clone(),
            conn,
            &session.id,
            self.next_req_id("detach"),
            before,
        );
        let info = AttachInfo {
            last_seq: attached.last_seq,
            cols: attached.cols,
            rows: attached.rows,
            pid: attached.pid,
            running: attached.running,
            exit_code: attached.exit_code,
            exit_signal: attached.exit_signal,
            ghostty_snapshot: attached.ghostty_snapshot,
            ghostty_snapshot_format: attached.ghostty_snapshot_format,
            ghostty_blocks: attached.ghostty_blocks,
            ghostty_placements: attached.ghostty_placements,
            ghostty_scrollback_truncated: attached.ghostty_scrollback_truncated,
        };
        Ok((info, stream, events))
    }

    pub async fn input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        data: &[u8],
    ) -> Result<(), Error> {
        let session = self.session(id).await?;
        self.input_session(ctx, &session, data).await
    }

    /// Input that a view of the terminal made in answer to a program's query.
    pub async fn view_reply(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        data: &[u8],
    ) -> Result<(), Error> {
        let session = self.session(id).await?;
        let params = InputParams {
            data: BASE64_STANDARD.encode(data),
            view_reply: true,
            ..InputParams::default()
        };
        let sent = self.call_persistent(ctx, &session, ptyworker::METHOD_INPUT, &params);
        sent.await.map(drop)
    }

    pub(super) async fn input_session(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        data: &[u8],
    ) -> Result<(), Error> {
        let params = InputParams {
            data: BASE64_STANDARD.encode(data),
            ..InputParams::default()
        };
        let sent = self.call_persistent(ctx, session, ptyworker::METHOD_INPUT, &params);
        let sent = sent.await.map(drop);
        sent.inspect_err(|err| {
            self.logf(format!(
                "worker backend input failed: session={} bytes={} err={err}",
                session.id,
                data.len()
            ));
        })
    }

    /// Input that has to reach the program within that time, or not at all.
    pub async fn place_input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        data: &[u8],
        limit: Duration,
    ) -> Result<(), Error> {
        let session = self.session(id).await?;
        let (ctx, _limit) = ctx.with_timeout(limit + DEFAULT_RPC_TIMEOUT);
        let params = InputParams {
            data: BASE64_STANDARD.encode(data),
            place_within_ms: limit.as_millis() as i64,
            ..InputParams::default()
        };
        let placed = self.call(&ctx, &session, ptyworker::METHOD_INPUT, &params);
        placed.await.map(drop)
    }

    pub async fn resize(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        size: ResizeParams,
    ) -> Result<ResizeResult, Error> {
        let session = self.session(id).await?;
        self.resize_session(ctx, &session, size).await
    }

    pub(super) async fn resize_session(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        size: ResizeParams,
    ) -> Result<ResizeResult, Error> {
        let method = ptyworker::METHOD_RESIZE;
        let (retried, answer) = self.call_persistent(ctx, session, method, &size).await?;
        let result: ptyworker::ResizeResult = decode_shared(&answer, method)?;
        Ok(ResizeResult {
            changed: retried || result.changed.unwrap_or(true),
            stream_ordered: result.stream_ordered.unwrap_or(false),
        })
    }

    pub async fn set_theme(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        theme: &TerminalTheme,
    ) -> Result<(), Error> {
        let session = self.session(id).await?;
        let set = self.call_persistent(ctx, &session, ptyworker::METHOD_SET_THEME, theme);
        set.await.map(drop)
    }

    pub async fn kill(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        signal: i32,
    ) -> Result<(), Error> {
        let session = self.session(id).await?;
        let (ctx, _limit) = with_rpc_timeout(ctx, KILL_RPC_TIMEOUT);
        let _ending = session.ending.lock().await;
        let params = SignalParams {
            signal: signal_name(signal).into(),
        };
        self.call_ending(&ctx, &session, ptyworker::METHOD_SIGNAL, &params)
            .await
    }

    pub async fn remove(self: &Arc<Self>, ctx: &CancelCtx, id: &str) -> Result<(), Error> {
        let session = self.session(id).await?;
        self.remove_session(ctx, &session).await
    }

    /// Removes the terminal only while it is that run of it.
    pub async fn remove_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        lifecycle_id: &str,
    ) -> Result<(), Error> {
        let session = self.sessions.read().get(id).cloned();
        match session.filter(|session| session.lifecycle_id == lifecycle_id) {
            Some(session) => self.remove_session(ctx, &session).await,
            None => Err(Error::says(Kind::SessionNotFound, id)),
        }
    }

    async fn remove_session(&self, ctx: &CancelCtx, session: &Arc<Session>) -> Result<(), Error> {
        let (ctx, _limit) = with_rpc_timeout(ctx, KILL_RPC_TIMEOUT);
        let removed = {
            let _ending = session.ending.lock().await;
            let method = ptyworker::METHOD_REMOVE;
            let removed = self.call_ending(&ctx, session, method, &Nothing {}).await;
            if removed.as_ref().map_or_else(Error::gone, |()| true) {
                self.forget_session(session).await;
                let signal = signal_name(libc::SIGTERM);
                self.report_exit(session, REMOVED_RUNTIME_EXIT_CODE, signal);
            }
            removed
        };
        if removed.as_ref().is_err_and(Error::gone) {
            remove_files(vec![session.registry_path.clone()]).await;
        }
        removed
    }

    async fn call_ending(
        &self,
        ctx: &CancelCtx,
        session: &Arc<Session>,
        method: &str,
        params: &impl Serialize,
    ) -> Result<(), Error> {
        if !self.is_current(session) {
            return Err(Error::says(Kind::SessionNotFound, &session.id));
        }
        self.call(ctx, session, method, params).await.map(drop)
    }

    pub(super) fn is_current(&self, session: &Arc<Session>) -> bool {
        let sessions = self.sessions.read();
        let current = sessions.get(&session.id);
        current.is_some_and(|current| Arc::ptr_eq(current, session))
    }

    async fn forget_session(&self, session: &Arc<Session>) {
        self.drop_session(session);
        self.release_incarnation_if_unused(&Incarnation::of(session))
            .await;
    }

    pub(super) fn drop_session(&self, session: &Arc<Session>) {
        let mut sessions = self.sessions.write();
        let current = sessions.get(&session.id);
        if current.is_some_and(|current| Arc::ptr_eq(current, session)) {
            sessions.remove(&session.id);
        }
    }

    pub fn terminal_ids(&self) -> Vec<String> {
        self.sessions.read().keys().cloned().collect()
    }

    /// The run of a terminal that this daemon started, empty for one that it recovered.
    pub fn runtime_lifecycle(&self, id: &str) -> Option<String> {
        let sessions = self.sessions.read();
        sessions.get(id).map(|session| session.lifecycle_id.clone())
    }

    pub fn worker_pids(&self) -> BTreeMap<String, i32> {
        self.pids_of(|pids| pids.worker)
    }

    pub fn shell_pids(&self) -> BTreeMap<String, i32> {
        self.pids_of(|pids| pids.child)
    }

    fn pids_of(&self, which: fn(Pids) -> i32) -> BTreeMap<String, i32> {
        let sessions = self.sessions.read();
        let pids = sessions.iter();
        pids.map(|(id, session)| (id.clone(), which(*session.pids.lock())))
            .filter(|(_, pid)| *pid > 0)
            .collect()
    }

    pub async fn recover(
        self: &Arc<Self>,
        ctx: &CancelCtx,
    ) -> Result<RecoveryReport, (RecoveryReport, Error)> {
        let mut report = RecoveryReport::default();
        let dir = self.registry_dir();
        for path in files::run(move |fs| json_files(fs, &dir, "")).await {
            if let Some(err) = ctx.err() {
                return Err((report, err.into()));
            }
            match self.recover_session(ctx, path).await {
                Recovered::Running => report.recovered += 1,
                Recovered::Pruned => report.pruned += 1,
                Recovered::Missing => report.missing += 1,
                Recovered::Failed => report.failed += 1,
            }
        }
        Ok(report)
    }

    async fn recover_session(self: &Arc<Self>, ctx: &CancelCtx, path: String) -> Recovered {
        let (backend, registry) = (self.clone(), path.clone());
        let read = files::run(move |fs| backend.read_recorded(fs, registry)).await;
        let session = match read {
            Ok(session) => session,
            Err(other) => return other,
        };
        if let Err(err) = self.probe_recovery_info(ctx, &session).await {
            if err.gone() {
                remove_files(vec![path]).await;
                return Recovered::Pruned;
            }
            if is_transient_recovery_error(&err) {
                self.logf(format!(
                    "worker recovery transient failure: session={} err={err}",
                    session.id
                ));
                return Recovered::Missing;
            }
            let backend = self.clone();
            files::run(move |fs| backend.quarantine(fs, &path, "rpc_unavailable")).await;
            return Recovered::Failed;
        }
        let session = self.keep_session(session).0;
        self.start_monitor(&session);
        Recovered::Running
    }

    fn read_recorded(&self, fs: &Fs, path: String) -> Result<Session, Recovered> {
        let pruned = || {
            let _ = fs.remove_file(&path);
            Recovered::Pruned
        };
        let entry = ptyworker::read_registry(fs, &path).map_err(|_| pruned())?;
        if entry.version != 1
            || entry.socket_path.is_empty()
            || validate_session_id(&entry.session_id).is_err()
        {
            return Err(pruned());
        }
        let Ok(socket) = self.recorded_socket(&entry.socket_path) else {
            self.quarantine(fs, &path, "socket_path_mismatch");
            return Err(Recovered::Failed);
        };
        if entry.daemon_instance_id != self.cfg.daemon_instance_id {
            self.quarantine(fs, &path, "ownership_mismatch");
            self.logf(format!(
                "PTY recovery ownership mismatch for session {} (pid={}): preserving the process",
                entry.session_id, entry.worker_pid
            ));
            return Err(Recovered::Failed);
        }
        if !pid_alive(entry.worker_pid) {
            return Err(pruned());
        }
        Ok(Session::recorded(entry, socket, path))
    }

    /// The session now known under that id, and whether it is this one.
    fn keep_session(&self, session: Session) -> (Arc<Session>, bool) {
        let mut sessions = self.sessions.write();
        if let Some(existing) = sessions.get(&session.id) {
            return (existing.clone(), false);
        }
        let session = Arc::new(session);
        sessions.insert(session.id.clone(), session.clone());
        (session, true)
    }

    pub async fn session_info(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
    ) -> Result<SessionInfo, Error> {
        let session = self.session(id).await?;
        let info = self.info(ctx, &session).await?;
        let claim = info.last_signal_claim.trim();
        let seen_at = parse_rfc3339(info.last_signal_at.trim()).filter(|_| !claim.is_empty());
        let last_signal = seen_at.map(|at| Observation {
            source: info.last_signal_source.clone(),
            claim: claim.into(),
            detail: info.last_signal_detail.clone(),
            at: clock::process().wall_at(at),
        });
        Ok(SessionInfo {
            session_id: id.into(),
            agent: info.agent,
            cwd: info.cwd,
            running: info.running,
            state: info.state,
            title: info.title,
            last_signal,
            cols: info.cols,
            rows: info.rows,
            pid: info.child_pid,
            last_seq: info.last_seq,
            exit_code: info.exit_code,
            exit_signal: info.exit_signal,
        })
    }

    /// The terminal format that the host serves, once it has said so.
    pub fn session_terminal_build(&self, id: &str) -> Option<String> {
        let session = self.sessions.read().get(id).cloned()?;
        let state = session.state.lock();
        state.snapshot_format.clone()
    }

    pub async fn session_launch_params(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<SessionLaunchParams, Error> {
        let path = self.session(id).await?.registry_path.clone();
        let entry = files::run(move |fs| ptyworker::read_registry(fs, &path)).await?;
        Ok(SessionLaunchParams {
            recorded: entry.launch_params_recorded,
            yolo_mode: entry.yolo_mode,
            approval_route: entry.approval_route,
            executable: entry.executable,
            claude_executable: entry.claude_executable,
            codex_executable: entry.codex_executable,
            model: entry.model.into(),
            effort: entry.effort,
            unattended_launch: entry.unattended_launch,
        })
    }

    pub async fn screen_snapshot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
    ) -> Result<ScreenSnapshotInfo, Error> {
        let session = self.session(id).await?;
        let shot = self.snapshot_of(ctx, &session).await?;
        let screen = (!shot.screen_snapshot.is_empty()).then_some(ViewportSnapshot {
            payload: shot.screen_snapshot,
            text: shot.screen_text,
            cols: shot.screen_cols,
            rows: shot.screen_rows,
        });
        Ok(ScreenSnapshotInfo {
            last_seq: shot.last_seq,
            cols: shot.cols,
            rows: shot.rows,
            running: shot.running,
            screen,
        })
    }

    pub(super) async fn snapshot_of(
        &self,
        ctx: &CancelCtx,
        session: &Session,
    ) -> Result<ScreenSnapshotResult, Error> {
        let method = ptyworker::METHOD_SCREEN_SNAPSHOT;
        decode(&self.call(ctx, session, method, &Nothing {}).await?)
    }

    pub async fn kitty_image(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        image_id: u32,
    ) -> Result<KittyImage, Error> {
        let session = self.session(id).await?;
        let params = KittyImageParams { image_id };
        let method = ptyworker::METHOD_KITTY_IMAGE;
        let answer = self.call(ctx, &session, method, &params).await?;
        kitty_image(decode(&answer).map_err(|err| err.within("decode kitty image result"))?)
    }

    /// Ok(false) for a terminal that is gone for certain, and an error where that cannot be told.
    pub async fn session_likely_alive(&self, ctx: &CancelCtx, id: &str) -> Result<bool, Error> {
        if validate_session_id(id).is_err() {
            return Ok(false);
        }
        let (path, wanted) = (self.session_registry_path(id), id.to_string());
        let entry = files::run(move |fs| ptyworker::read_registry(fs, &path)).await;
        let entry = match entry {
            Err(err) if err.is_missing() => return Ok(false),
            Err(err) => {
                let what = format!("read worker registry for {id}");
                return Err(Error::from(err).within(&what));
            }
            Ok(entry) => entry,
        };
        if entry.session_id != wanted
            || entry.daemon_instance_id != self.cfg.daemon_instance_id
            || !pid_alive(entry.worker_pid)
        {
            return Ok(false);
        }
        let Ok(socket) = self.recorded_socket(&entry.socket_path) else {
            return Ok(false);
        };
        if let Err(err) = stat(&socket).await {
            return match err.is(Kind::FileMissing) {
                true => Ok(false),
                false => Err(err.within(&format!("stat worker socket for {id}"))),
            };
        }
        let session = Session::recorded(entry, socket, String::new());
        let (ctx, _limit) = ctx.with_timeout(LIVENESS_RPC_TIMEOUT);
        let method = ptyworker::METHOD_HEALTH;
        match self.call(&ctx, &session, method, &Nothing {}).await {
            Ok(_) => Ok(true),
            Err(err) if err.gone() => Ok(false),
            Err(err) => Err(err.within(&format!("worker liveness probe failed for {id}"))),
        }
    }

    /// Lets go of every host. The terminals run on. It waits for no report of an exit that is still being handled.
    pub async fn shutdown(&self) {
        self.close_monitors().await;
        self.close_controls().await;
        self.tasks.end();
    }

    pub(super) async fn session(self: &Arc<Self>, id: &str) -> Result<Arc<Session>, Error> {
        let not_found = || Error::says(Kind::SessionNotFound, id);
        validate_session_id(id).map_err(|_| not_found())?;
        let known = self.sessions.read().get(id).cloned();
        if let Some(session) = known {
            return Ok(session);
        }
        let (backend, wanted) = (self.clone(), id.to_string());
        let read = files::run(move |fs| backend.read_unknown(fs, &wanted)).await;
        let session = read.ok_or_else(not_found)?;
        let (ctx, _limit) = CancelCtx::background().with_timeout(LIVENESS_RPC_TIMEOUT);
        if let Err(err) = self.probe_recovery_info(&ctx, &session).await {
            if err.gone() {
                remove_files(vec![session.registry_path]).await;
                return Err(not_found());
            }
            return Err(err);
        }
        let (session, new) = self.keep_session(session);
        if new {
            self.start_monitor(&session);
        }
        Ok(session)
    }

    fn read_unknown(&self, fs: &Fs, id: &str) -> Option<Session> {
        let path = self.session_registry_path(id);
        let entry = match ptyworker::read_registry(fs, &path) {
            Ok(entry) => entry,
            Err(err) => {
                if !err.is_missing() {
                    self.logf(format!(
                        "worker backend getSession: read registry failed: session={id} err={err}"
                    ));
                }
                return None;
            }
        };
        if entry.session_id != id || entry.daemon_instance_id != self.cfg.daemon_instance_id {
            return None;
        }
        let Ok(socket) = self.recorded_socket(&entry.socket_path) else {
            self.quarantine(fs, &path, "socket_path_mismatch");
            return None;
        };
        let reachable = pid_alive(entry.worker_pid)
            && match fs.metadata(&socket) {
                Ok(_) => true,
                Err(err) => {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        let err = PathError::new("stat", &socket, err);
                        self.logf(format!("worker backend getSession: stat socket failed: session={id} path={socket} err={err}"));
                    }
                    false
                }
            };
        if !reachable {
            let _ = fs.remove_file(&path);
            return None;
        }
        Some(Session::recorded(entry, socket, path))
    }

    pub(super) async fn info(
        &self,
        ctx: &CancelCtx,
        session: &Session,
    ) -> Result<InfoResult, Error> {
        let method = ptyworker::METHOD_INFO;
        decode(&self.call(ctx, session, method, &Nothing {}).await?)
    }

    #[expect(clippy::disallowed_methods, reason = "it paces retries of a socket")]
    async fn probe_recovery_info(&self, ctx: &CancelCtx, session: &Session) -> Result<(), Error> {
        let mut backoff = RECOVERY_BACKOFF;
        let mut attempt = 1;
        loop {
            if let Some(err) = ctx.err() {
                return Err(err.into());
            }
            let (limited, _limit) = ctx.with_timeout(RECOVERY_ATTEMPT_LIMIT);
            let Err(err) = self.info(&limited, session).await else {
                return Ok(());
            };
            if !is_transient_recovery_error(&err) || attempt == RECOVERY_ATTEMPTS {
                return Err(err);
            }
            ctx.wait(tokio::time::sleep(backoff)).await?;
            backoff *= 2;
            attempt += 1;
        }
    }

    fn recorded_socket(&self, socket: &str) -> Result<String, String> {
        ptyhost::validate_socket_path(&self.cfg.data_root, &self.cfg.daemon_instance_id, socket)?;
        Ok(clean(socket))
    }

    fn quarantine(&self, fs: &Fs, path: &str, reason: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "it only makes the name of a file unlike any other"
        )]
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_secs();
        let root = ptyhost::root(&self.cfg.data_root, &self.cfg.daemon_instance_id);
        let name = format!("{}.{reason}.{now}", base(path));
        let dest = join(&[&root, "quarantine", &name]);
        self.logf(match fs.rename(path, &dest) {
            Ok(()) => {
                format!("worker registry quarantined: path={path} reason={reason} dest={dest}")
            }
            Err(err) => format!(
                "worker registry quarantine failed: path={path} reason={reason} err=rename {path} {dest}: {}",
                os_error(&err)
            ),
        });
    }

    /// For a session whose host is lost: nothing else ends what it left running.
    pub(super) async fn evict_lost_session(self: Arc<Self>, session: Arc<Session>) {
        let path = session.registry_path.clone();
        let entry = files::run(move |fs| ptyworker::read_registry(fs, &path).ok()).await;
        let known = session.pids.lock().worker;
        let recorded = entry.as_ref().map_or(0, |entry| entry.worker_pid);
        let worker = if known > 0 { known } else { recorded.max(0) };
        self.forget_session(&session).await;
        if let Some(entry) = entry.filter(|entry| entry.worker_pid == worker) {
            self.end_group_outliving_host(&session, worker, entry.child_pid);
        }
        remove_files(vec![session.registry_path.clone()]).await;
        self.report_exit(&session, 1, RUNTIME_LOST_SIGNAL);
    }

    fn end_group_outliving_host(&self, session: &Session, worker: i32, child: i32) {
        if pid_alive(worker) || child <= 0 {
            return;
        }
        let id = &session.id;
        if unsafe { libc::kill(-child, libc::SIGKILL) } == 0 {
            return self.logf(format!("worker backend: killed process group {child} of session {id}, which outlived its runtime {worker}"));
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            let err = os_error(&err);
            self.logf(format!("worker backend: killing process group {child} of session {id} after its runtime {worker} ended: {err}"));
        }
    }

    pub(super) async fn handle_lifecycle_event(&self, session: &Session, event: EventEnvelope) {
        match event.event.as_str() {
            ptyworker::EVENT_TITLE_CHANGED => {
                if let (Some(title), Some(hooks)) = (event.title, self.hooks()) {
                    hooks.on_title(session.id.clone(), title).await;
                }
            }
            ptyworker::EVENT_STATE_CHANGED => {
                let state = event.state.as_deref().unwrap_or_default().trim();
                if let (false, Some(hooks)) = (state.is_empty(), self.hooks()) {
                    let seen = observation(&event, state);
                    hooks.on_state(session.id.clone(), seen).await;
                }
            }
            ptyworker::EVENT_EXIT => {
                let signal = event.exit_signal.unwrap_or_default();
                self.report_exit(session, event.exit_code.unwrap_or(0), &signal);
            }
            ptyworker::EVENT_TEARDOWN_ESCALATED => {
                if let (Some(reason), Some(signal)) = (event.reason, event.exit_signal) {
                    self.logf(format!(
                        "session teardown escalated for {}: requested={} escalation={}",
                        session.id,
                        reason.trim(),
                        signal.trim()
                    ));
                }
            }
            _ => {}
        }
    }

    /// A question about the text of a terminal, which ends with its context. The outer error is for one without an answer.
    async fn text_call<T: DeserializeOwned>(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        method: &str,
        params: &impl Serialize,
    ) -> Result<Result<T, Error>, Error> {
        let mut conn = {
            let (greeting, _limit) = with_default_rpc_timeout(ctx);
            self.connect(&greeting, session).await?
        };
        let call = self.exchange(&mut conn, ctx.deadline(), session, "", method);
        let answer = ctx.wait(call.with(params)).await??;
        Ok(match answer.ok {
            true => decode(&answer.result),
            false => Err(rpc_error(&session.id, answer.error)),
        })
    }

    pub async fn read_text(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        mode: &str,
        lines: i64,
    ) -> Result<ReadTextInfo, Error> {
        let session = self.session(id).await?;
        let (ctx, _limit) = with_default_rpc_timeout(ctx);
        let params = ReadTextParams {
            mode: mode.into(),
            lines,
        };
        self.text_call(&ctx, &session, ptyworker::METHOD_READ_TEXT, &params)
            .await?
    }

    /// Waits for as long as the context does.
    pub async fn wait_block(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        params: &WaitBlockParams,
    ) -> Result<WaitBlockResult, Error> {
        let session = self.session(id).await?;
        pausepoint::at("pty-wait-block").await;
        let waited = self.text_call(ctx, &session, ptyworker::METHOD_WAIT_BLOCK, params);
        let unanswered = match waited.await {
            Ok(answered) => return answered,
            Err(err) => err,
        };
        let exit = session.state.lock().exit.clone();
        match exit.filter(|exit| ctx.err().is_none() && !exit.runtime_lost()) {
            None => Err(unanswered),
            Some(exit) => Ok(WaitBlockResult {
                exited: true,
                exit_code: Some(exit.exit_code),
                ..WaitBlockResult::default()
            }),
        }
    }
}

enum Recovered {
    Running,
    Pruned,
    Missing,
    Failed,
}

pub(super) fn decode_shared<T: DeserializeOwned>(
    answer: &super::link::Answer,
    method: &str,
) -> Result<T, Error> {
    decode(answer).map_err(|err| err.within(&format!("decode shared PTY host {method} result")))
}

fn shared_host_binary(fs: &Fs) -> String {
    let explicit = trimmed_env("ATTN_PTY_HOST_BINARY");
    let beside = std::env::current_exe().ok().map(|this| {
        let this = this.to_string_lossy();
        join(&[&dir(&this), ptyhost::BINARY_NAME])
    });
    let candidates = std::iter::once(explicit).chain(beside);
    first_executable_path(fs, candidates).unwrap_or_else(|| ptyhost::BINARY_NAME.into())
}

/// The records in a folder whose names start so, in order.
pub(super) fn json_files(fs: &Fs, dir: &str, prefix: &str) -> Vec<String> {
    let entries = fs.read_dir(dir).unwrap_or_default();
    let names = entries
        .iter()
        .filter_map(|entry| entry.file_name().into_string().ok());
    let mut paths: Vec<String> = names
        .filter(|name| name.starts_with(prefix) && name.ends_with(".json"))
        .map(|name| join(&[dir, &name]))
        .collect();
    paths.sort();
    paths
}

pub(super) async fn remove_files(paths: Vec<String>) {
    files::run(move |fs| {
        for path in paths {
            let _ = fs.remove_file(path);
        }
    })
    .await;
}

pub(super) async fn stat(path: &str) -> Result<(), Error> {
    let path = path.to_string();
    let found = files::run(move |fs| match fs.metadata(&path) {
        Ok(_) => Ok(()),
        Err(err) => Err(PathError::new("stat", &path, err)),
    });
    Ok(found.await?)
}

fn signal_name(signal: i32) -> &'static str {
    match signal {
        libc::SIGINT => "SIGINT",
        libc::SIGHUP => "SIGHUP",
        libc::SIGKILL => "SIGKILL",
        _ => "SIGTERM",
    }
}

/// Whether there is such a process, one that ended and that nobody collected included.
pub(super) fn pid_alive(pid: i32) -> bool {
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

pub(super) fn validate_session_id(session_id: &str) -> Result<(), Error> {
    let id = session_id.trim();
    if id.is_empty() {
        return Err(Error::new("missing session id"));
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || "-_.:".contains(c);
    if id.contains("..") || !id.chars().all(allowed) {
        let id = quote(session_id);
        return Err(Error::new(format!("invalid session id: {id}")));
    }
    Ok(())
}
