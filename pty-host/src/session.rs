use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;
use serde_json::{Value, json};

use crate::ghostty::{HandoverScreen, Terminal, Theme};
use crate::handover::SessionHandoff;
use crate::input_queue::{InputQueue, start_writer};
use crate::outbox::{Line, Outbox, Refused};
use crate::output_batch::{OUTPUT_BATCH_MAX_BYTES, OutputBatch};
use crate::protocol::{
    ERR_INPUT_QUEUE_FULL, ERR_IO, ERR_SESSION_NOT_RUNNING, PreparedLaunchAttempt, SpawnParams,
    desync_event, exit_event, kitty_placements_event, output_event, resize_event, rfc3339,
    state_event, title_event,
};
use crate::queries::{
    ColorScheme, TerminalQueryStream, color_scheme_report, theme_color_scheme,
    track_color_scheme_reports,
};
use crate::quiesce::{Quiesce, set_cloexec};
use crate::signals::{self, SignalObserver};
use crate::wire::{WireFeeder, mint_epoch};

const READER_STACK_BYTES: usize = 256 * 1024;
const READ_BUFFER_BYTES: usize = 4 * 1024;
const OUTPUT_EVENT_MAX_BYTES: usize = (256 + 16) * 1024;
const _: () = assert!(OUTPUT_BATCH_MAX_BYTES + READ_BUFFER_BYTES <= OUTPUT_EVENT_MAX_BYTES);
const EXITED_SESSION_TTL: Duration = Duration::from_secs(45);
pub(crate) const TERMINATE_TIMEOUT: Duration = Duration::from_secs(10);
const SIGTERM_TO_HUP_GRACE: Duration = Duration::from_secs(2);
const SHELL_CLOSE_GRACE: Duration = Duration::from_millis(500);
const EXIT_DRAIN_GRACE: Duration = Duration::from_millis(500);

pub type Cleanup = Arc<dyn Fn(String) + Send + Sync>;
pub type Broadcast = Arc<dyn Fn(Value) + Send + Sync>;
type ChildExit = (i32, Option<String>);

pub struct SessionRuntime {
    cleanup: Cleanup,
    broadcast: Broadcast,
    reaper: ChildReaper,
    quiesce: Arc<Quiesce>,
}

impl SessionRuntime {
    pub fn new(
        cleanup: Cleanup,
        broadcast: Broadcast,
        reaper: ChildReaper,
        quiesce: Arc<Quiesce>,
    ) -> Self {
        Self {
            cleanup,
            broadcast,
            reaper,
            quiesce,
        }
    }
}

#[derive(Clone)]
pub struct ChildReaper {
    shared: Arc<ChildReaperShared>,
}

struct ChildReaperShared {
    sessions: Mutex<HashMap<i32, Weak<Session>>>,
    reaping: Mutex<()>,
}

impl ChildReaper {
    pub fn start() -> Result<Self, String> {
        block_sigchld()?;
        let shared = Arc::new(ChildReaperShared {
            sessions: Mutex::new(HashMap::new()),
            reaping: Mutex::new(()),
        });
        let thread_shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("pty-child-reaper".to_owned())
            .stack_size(64 * 1024)
            .spawn(move || reap_children(&thread_shared))
            .map_err(|error| format!("start child reaper: {error}"))?;
        Ok(Self { shared })
    }

    pub fn pause(&self) -> MutexGuard<'_, ()> {
        self.shared
            .reaping
            .lock()
            .expect("child reaper gate poisoned")
    }

    fn collect(&self) {
        let _reaping = self.pause();
        reap_registered_children(&self.shared);
    }

    fn register(&self, session: &Arc<Session>) {
        self.shared
            .sessions
            .lock()
            .expect("child reaper mutex poisoned")
            .insert(session.child_pid, Arc::downgrade(session));
        wake_child_reaper();
    }
}

#[derive(Serialize)]
pub struct RegistryEntry {
    pub version: u8,
    pub daemon_instance_id: String,
    pub session_id: String,
    pub worker_pid: u32,
    pub child_pid: i32,
    pub socket_path: String,
    pub agent: String,
    pub cwd: String,
    pub started_at: String,
    pub control_token: String,
    pub launch_params_recorded: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub yolo_mode: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub approval_route: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub executable: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub claude_executable: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub codex_executable: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub unattended_launch: Value,
    pub runtime_kind: &'static str,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

struct Model {
    prompt_expected: bool,
    wire: WireFeeder,
    signals: SignalObserver,
    queries: TerminalQueryStream,
    theme: Theme,
    reported_scheme: ColorScheme,
    color_scheme_reports: bool,
    seq: u32,
    cols: u16,
    rows: u16,
    cell_width: u16,
    cell_height: u16,
    pixel_width: u16,
    pixel_height: u16,
}

const LAUNCH_STATE: &str = "working";

struct Lifecycle {
    running: bool,
    state: String,
    state_detail: String,
    state_source: &'static str,
    state_observed_at: String,
    exit_code: Option<i32>,
    exit_signal: Option<String>,
}

struct Subscriber {
    connection_id: String,
    sender: Outbox,
    shutdown: UnixStream,
}

struct DeliveryGate {
    admission: Mutex<()>,
    boundary: Mutex<()>,
}

struct OutputAdmission<'a> {
    gate: &'a DeliveryGate,
    _admission: MutexGuard<'a, ()>,
}

impl DeliveryGate {
    fn new() -> Self {
        Self {
            admission: Mutex::new(()),
            boundary: Mutex::new(()),
        }
    }

    fn admit_output(&self) -> OutputAdmission<'_> {
        OutputAdmission {
            gate: self,
            _admission: self.admission.lock().expect("delivery admission poisoned"),
        }
    }

    fn admit_resize(&self) -> MutexGuard<'_, ()> {
        let admission = self.admission.lock().expect("delivery admission poisoned");
        let boundary = self.boundary.lock().expect("delivery boundary poisoned");
        drop(admission);
        boundary
    }
}

impl OutputAdmission<'_> {
    fn delivery(&self) -> MutexGuard<'_, ()> {
        self.gate
            .boundary
            .lock()
            .expect("delivery boundary poisoned")
    }
}

pub struct Session {
    pub id: String,
    lifecycle_id: String,
    pub agent: String,
    pub cwd: String,
    pub child_pid: i32,
    pub attempt_index: usize,
    pub registry_path: String,

    master: Mutex<Option<File>>,
    input_queue: Arc<InputQueue>,
    model: Mutex<Model>,
    text_changed: Condvar,
    // Admission hands an already-read chunk to delivery before resize can cross
    // the subscriber boundary.
    delivery: DeliveryGate,
    lifecycle: Mutex<Lifecycle>,
    lifecycle_changed: Condvar,
    reader_finished: AtomicBool,
    exit_seen: AtomicBool,
    exit_grace_over: AtomicBool,
    reaper: ChildReaper,
    signal_order: Mutex<()>,
    subscribers: Mutex<HashMap<String, Subscriber>>,
    watchers: Mutex<HashMap<String, Outbox>>,
    cleanup_dir: String,
    cleanup: Cleanup,
    broadcast: Broadcast,
    quiesce: Arc<Quiesce>,
    removing: AtomicBool,
    connections: AtomicUsize,
    cleanup_scheduled: AtomicBool,
    cleaned: AtomicBool,
    ownership: Mutex<Ownership>,
}

enum Ownership {
    Pending(Box<RegistryEntry>),
    Committed,
    Abandoned,
}

struct Parts {
    id: String,
    lifecycle_id: String,
    agent: String,
    cwd: String,
    child_pid: i32,
    attempt_index: usize,
    registry_path: String,
    cleanup_dir: String,
    master: Option<File>,
    input_queue: InputQueue,
    model: Model,
    lifecycle: Lifecycle,
    ownership: Ownership,
}

pub enum Commit {
    Committed,
    AlreadyCommitted,
    Abandoned,
}

impl Session {
    pub fn spawn(
        params: SpawnParams,
        registry_path: String,
        daemon_instance_id: &str,
        socket_path: &str,
        control_token: &str,
        runtime: SessionRuntime,
    ) -> Result<Arc<Self>, String> {
        let cols = params.cols.max(1);
        let rows = params.rows.max(1);
        if params.session_id.trim().is_empty() {
            return Err("missing session id".to_owned());
        }
        if params.attempts.is_empty() {
            return Err("no prepared launch attempts".to_owned());
        }

        let mut terminal = Terminal::new(cols, rows)?;
        terminal.set_theme(&params.theme)?;
        let theme = params.theme.clone();
        let reported_scheme = theme_color_scheme(&theme);
        let (master, child_pid, attempt_index) = spawn_attempts(&params.attempts, cols, rows)?;
        cleanup_unused_attempts(&params.attempts, attempt_index);

        let pty_reader = clone_master(&master)?;
        let pty_writer = clone_master(&master)?;
        let SessionRuntime {
            cleanup,
            broadcast,
            reaper,
            quiesce,
        } = runtime;
        let cleanup_dir = params.attempts[attempt_index].cleanup_dir.clone();
        let session = Arc::new(Self::assemble(
            Parts {
                id: params.session_id.clone(),
                lifecycle_id: params.lifecycle_id.clone(),
                agent: params.agent.clone(),
                cwd: params.cwd.clone(),
                child_pid,
                attempt_index,
                registry_path,
                cleanup_dir,
                master: Some(master),
                input_queue: InputQueue::new(&[])?,
                model: Model {
                    wire: WireFeeder::new(terminal, mint_epoch()),
                    prompt_expected: integration_expected(&params.attempts[attempt_index]),
                    signals: SignalObserver::new(&params.agent, &params.title_signals, &params.cwd),
                    queries: TerminalQueryStream::default(),
                    theme,
                    reported_scheme,
                    color_scheme_reports: false,
                    seq: 0,
                    cols,
                    rows,
                    cell_width: 0,
                    cell_height: 0,
                    pixel_width: 0,
                    pixel_height: 0,
                },
                lifecycle: Lifecycle {
                    running: true,
                    state: LAUNCH_STATE.to_owned(),
                    state_detail: String::new(),
                    state_source: signals::WORKER_INFO,
                    state_observed_at: String::new(),
                    exit_code: None,
                    exit_signal: None,
                },
                ownership: Ownership::Abandoned,
            },
            cleanup,
            broadcast,
            reaper.clone(),
            quiesce,
        ));

        let entry = RegistryEntry {
            version: 1,
            daemon_instance_id: daemon_instance_id.to_owned(),
            session_id: params.session_id,
            worker_pid: std::process::id(),
            child_pid,
            socket_path: socket_path.to_owned(),
            agent: params.agent,
            cwd: params.cwd,
            started_at: unix_timestamp().to_string(),
            control_token: control_token.to_owned(),
            launch_params_recorded: true,
            yolo_mode: params.yolo_mode,
            approval_route: params.approval_route,
            executable: params.executable,
            claude_executable: params.claude_executable,
            codex_executable: params.codex_executable,
            model: params.model,
            effort: params.effort,
            unattended_launch: params.unattended_launch,
            runtime_kind: "rust_host",
        };
        *session.ownership.lock().expect("ownership mutex poisoned") =
            Ownership::Pending(Box::new(entry));

        if let Err(error) = session
            .start_input_writer(pty_writer)
            .and_then(|()| start_reader(Arc::clone(&session), pty_reader))
        {
            abort_spawn(&session);
            return Err(error);
        }
        reaper.register(&session);
        Ok(session)
    }

    fn assemble(
        parts: Parts,
        cleanup: Cleanup,
        broadcast: Broadcast,
        reaper: ChildReaper,
        quiesce: Arc<Quiesce>,
    ) -> Self {
        Self {
            id: parts.id,
            lifecycle_id: parts.lifecycle_id,
            agent: parts.agent,
            cwd: parts.cwd,
            child_pid: parts.child_pid,
            attempt_index: parts.attempt_index,
            registry_path: parts.registry_path,
            master: Mutex::new(parts.master),
            input_queue: Arc::new(parts.input_queue),
            model: Mutex::new(parts.model),
            text_changed: Condvar::new(),
            delivery: DeliveryGate::new(),
            lifecycle: Mutex::new(parts.lifecycle),
            lifecycle_changed: Condvar::new(),
            reader_finished: AtomicBool::new(false),
            exit_seen: AtomicBool::new(false),
            exit_grace_over: AtomicBool::new(false),
            reaper,
            signal_order: Mutex::new(()),
            subscribers: Mutex::new(HashMap::new()),
            watchers: Mutex::new(HashMap::new()),
            cleanup_dir: parts.cleanup_dir,
            cleanup,
            broadcast,
            quiesce,
            removing: AtomicBool::new(false),
            connections: AtomicUsize::new(0),
            cleanup_scheduled: AtomicBool::new(false),
            cleaned: AtomicBool::new(false),
            ownership: Mutex::new(parts.ownership),
        }
    }

    pub fn freeze_output(&self) -> (MutexGuard<'_, ()>, MutexGuard<'_, ()>) {
        let admission = self
            .delivery
            .admission
            .lock()
            .expect("delivery admission poisoned");
        let boundary = self
            .delivery
            .boundary
            .lock()
            .expect("delivery boundary poisoned");
        (admission, boundary)
    }

    pub fn is_pending(&self) -> bool {
        matches!(
            *self.ownership.lock().expect("ownership mutex poisoned"),
            Ownership::Pending(_)
        )
    }

    pub fn capture_handoff(
        &self,
        screen_path: String,
    ) -> Result<(SessionHandoff, HandoverScreen), String> {
        let model = self.model.lock().expect("model mutex poisoned");
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        let master_fd = if lifecycle.running {
            self.master
                .lock()
                .expect("master mutex poisoned")
                .as_ref()
                .map(AsRawFd::as_raw_fd)
        } else {
            None
        };
        let screen = model.wire.terminal().handover_vt()?;
        let handoff = SessionHandoff {
            id: self.id.clone(),
            lifecycle_id: self.lifecycle_id.clone(),
            agent: self.agent.clone(),
            cwd: self.cwd.clone(),
            child_pid: self.child_pid,
            attempt_index: self.attempt_index,
            registry_path: self.registry_path.clone(),
            cleanup_dir: self.cleanup_dir.clone(),
            master_fd,
            alternate_screen_path: screen
                .alternate
                .as_ref()
                .map(|_| format!("{screen_path}.alt")),
            screen_path,
            removing: self.removing.load(Ordering::Acquire)
                || matches!(
                    *self.ownership.lock().expect("ownership mutex poisoned"),
                    Ownership::Abandoned
                ),
            seq: model.seq,
            cols: model.cols,
            rows: model.rows,
            cell_width: model.cell_width,
            cell_height: model.cell_height,
            pixel_width: model.pixel_width,
            pixel_height: model.pixel_height,
            theme: model.theme.clone(),
            color_scheme_reports: model.color_scheme_reports,
            blocks: model.wire.snapshot_blocks(),
            pending_input: BASE64.encode(self.input_queue.pending()),
            prompt_expected: model.prompt_expected,
            next_block_id: model.wire.next_block_id(),
            program_status_reported: model.signals.program_status_reported(),
            title_signals: Some(model.signals.title_signals().to_owned()),
            shell: model.signals.shell_state(),
            title: model.signals.title.clone(),
            running: lifecycle.running,
            state: lifecycle.state.clone(),
            state_detail: lifecycle.state_detail.clone(),
            state_source: lifecycle.state_source.to_owned(),
            state_observed_at: lifecycle.state_observed_at.clone(),
            exit_code: lifecycle.exit_code,
            exit_signal: lifecycle.exit_signal.clone(),
        };
        Ok((handoff, screen))
    }

    pub fn adopt(
        handoff: &SessionHandoff,
        screen: &HandoverScreen,
        runtime: SessionRuntime,
    ) -> Result<Arc<Self>, String> {
        let wire = WireFeeder::adopt(
            screen,
            (handoff.cols, handoff.rows),
            (handoff.cell_width, handoff.cell_height),
            &handoff.theme,
            &handoff.blocks,
            handoff.next_block_id,
        )?;
        let mut signals =
            SignalObserver::new(&handoff.agent, handoff.title_signals(), &handoff.cwd);
        signals.restore_program_status(handoff.program_status_reported);
        signals.restore_shell_state(handoff.shell);
        signals.title = handoff.title.clone();
        let pending_input = BASE64
            .decode(&handoff.pending_input)
            .map_err(|error| format!("decode pending input: {error}"))?;
        let SessionRuntime {
            cleanup,
            broadcast,
            reaper,
            quiesce,
        } = runtime;
        let session = Arc::new(Self::assemble(
            Parts {
                id: handoff.id.clone(),
                lifecycle_id: handoff.lifecycle_id.clone(),
                agent: handoff.agent.clone(),
                cwd: handoff.cwd.clone(),
                child_pid: handoff.child_pid,
                attempt_index: handoff.attempt_index,
                registry_path: handoff.registry_path.clone(),
                cleanup_dir: handoff.cleanup_dir.clone(),
                master: None,
                input_queue: InputQueue::new(&pending_input)?,
                model: Model {
                    wire,
                    prompt_expected: handoff.prompt_expected,
                    signals,
                    queries: TerminalQueryStream::default(),
                    reported_scheme: theme_color_scheme(&handoff.theme),
                    theme: handoff.theme.clone(),
                    color_scheme_reports: handoff.color_scheme_reports,
                    seq: handoff.seq,
                    cols: handoff.cols,
                    rows: handoff.rows,
                    cell_width: handoff.cell_width,
                    cell_height: handoff.cell_height,
                    pixel_width: handoff.pixel_width,
                    pixel_height: handoff.pixel_height,
                },
                lifecycle: Lifecycle {
                    running: handoff.running,
                    state: handoff.state.clone(),
                    state_detail: handoff.state_detail.clone(),
                    state_source: if handoff.state_source == signals::PROGRAM_STATUS {
                        signals::PROGRAM_STATUS
                    } else if handoff.state == LAUNCH_STATE {
                        signals::WORKER_INFO
                    } else {
                        signals::HEARTBEAT
                    },
                    state_observed_at: handoff.state_observed_at.clone(),
                    exit_code: handoff.exit_code,
                    exit_signal: handoff.exit_signal.clone(),
                },
                ownership: Ownership::Committed,
            },
            cleanup,
            broadcast,
            reaper.clone(),
            quiesce,
        ));
        Ok(session)
    }

    pub fn resume_adopted(
        self: &Arc<Self>,
        master_fd: Option<RawFd>,
        reaper: &ChildReaper,
    ) -> Result<(), String> {
        let Some(fd) = master_fd else {
            self.reader_finished.store(true, Ordering::Release);
            reaper.register(self);
            self.schedule_cleanup();
            return Ok(());
        };
        let (pty_reader, pty_writer) = {
            let mut master = self.master.lock().expect("master mutex poisoned");
            let master = master.insert(unsafe { File::from_raw_fd(fd) });
            set_cloexec(fd, true)?;
            (clone_master(master)?, clone_master(master)?)
        };
        self.start_input_writer(pty_writer)?;
        start_reader(Arc::clone(self), pty_reader)?;
        reaper.register(self);
        Ok(())
    }

    pub fn finish_adopted_removal(self: &Arc<Self>) {
        let session = Arc::clone(self);
        if let Err(error) = thread::Builder::new()
            .name(format!("pty-remove-{}", self.id))
            .stack_size(128 * 1024)
            .spawn(move || session.remove())
        {
            eprintln!(
                "terminal {} removal could not resume after the handover: {error}",
                self.id
            );
        }
    }

    pub fn note_connected(&self) {
        self.connections.fetch_add(1, Ordering::AcqRel);
    }

    pub fn note_disconnected(self: &Arc<Self>) {
        let previous = self.connections.fetch_sub(1, Ordering::AcqRel);
        debug_assert!(previous > 0);
        if previous == 1 && !self.is_running() {
            self.schedule_cleanup();
        }
    }

    pub fn info(&self) -> Value {
        let model = self.model.lock().expect("model mutex poisoned");
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        let mut result = json!({
            "running": lifecycle.running,
            "agent": self.agent,
            "cwd": self.cwd,
            "title": model.signals.title.title(),
            "cols": model.cols,
            "rows": model.rows,
            "worker_pid": std::process::id(),
            "child_pid": self.child_pid,
            "last_seq": model.seq,
            "state": lifecycle.state
        });
        if !lifecycle.state.is_empty() {
            result["last_signal_claim"] = Value::String(lifecycle.state.clone());
            result["last_signal_source"] = Value::String(lifecycle.state_source.to_owned());
            result["last_signal_detail"] = Value::String(lifecycle.state_detail.clone());
            result["last_signal_at"] = Value::String(lifecycle.state_observed_at.clone());
        }
        add_exit_fields(&mut result, &lifecycle);
        result
    }

    pub fn attach(
        &self,
        request_id: &str,
        subscriber_id: String,
        connection_id: String,
        sender: Outbox,
        shutdown: UnixStream,
        omit_replay: bool,
    ) -> Option<bool> {
        let model = self.model.lock().expect("model mutex poisoned");
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        let mut result = json!({
            "last_seq": model.seq,
            "cols": model.cols,
            "rows": model.rows,
            "pid": self.child_pid,
            "running": lifecycle.running,
            "ghostty_snapshot_format": env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT"),
            "ghostty_blocks": model.wire.snapshot_blocks(),
            "ghostty_placements": model.wire.snapshot_placements().unwrap_or_default(),
            "ghostty_scrollback_truncated": false
        });
        if !omit_replay {
            let snapshot = model.wire.terminal().snapshot();
            if !snapshot.is_empty() {
                result["ghostty_snapshot"] = Value::String(BASE64.encode(snapshot));
            }
        }
        add_exit_fields(&mut result, &lifecycle);
        drop(lifecycle);
        let mut subscribers = self.subscribers.lock().expect("subscribers mutex poisoned");
        if self.cleaned.load(Ordering::Acquire) {
            return None;
        }
        let sent = sender.send(&crate::protocol::response(request_id, result));
        let replaced = if sent {
            subscribers.insert(
                subscriber_id,
                Subscriber {
                    connection_id,
                    sender,
                    shutdown,
                },
            )
        } else {
            None
        };
        drop(subscribers);
        drop(model);
        if let Some(replaced) = replaced {
            let _ = replaced.shutdown.shutdown(std::net::Shutdown::Both);
        }
        Some(sent)
    }

    pub fn detach(&self, subscriber_id: &str, connection_id: &str) {
        let mut subscribers = self.subscribers.lock().expect("subscribers mutex poisoned");
        let owned = subscribers
            .get(subscriber_id)
            .is_some_and(|subscriber| subscriber.connection_id == connection_id);
        if owned {
            subscribers.remove(subscriber_id);
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    pub fn watch(&self, watcher_id: String, sender: Outbox) -> Value {
        let model = self.model.lock().expect("model mutex poisoned");
        self.watchers
            .lock()
            .expect("watchers mutex poisoned")
            .insert(watcher_id, sender.clone());
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        let _ = sender.offer_value(&self.title_event(&model.signals.title.title()));
        let _ = sender.offer_value(&state_event(
            &self.id,
            &self.lifecycle_id,
            &lifecycle.state,
            &lifecycle.state_detail,
            lifecycle.state_source,
            &lifecycle.state_observed_at,
        ));
        if !lifecycle.running {
            let _ = sender.offer_value(&exit_event(
                &self.id,
                &self.lifecycle_id,
                lifecycle.exit_code.unwrap_or_default(),
                lifecycle.exit_signal.as_deref(),
            ));
        }
        json!({"ok": true})
    }

    pub fn unwatch(&self, watcher_id: &str) {
        self.watchers
            .lock()
            .expect("watchers mutex poisoned")
            .remove(watcher_id);
    }

    pub fn lifecycle_events(&self) -> Vec<Value> {
        let model = self.model.lock().expect("model mutex poisoned");
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        let mut events = vec![
            self.title_event(&model.signals.title.title()),
            state_event(
                &self.id,
                &self.lifecycle_id,
                &lifecycle.state,
                &lifecycle.state_detail,
                lifecycle.state_source,
                &lifecycle.state_observed_at,
            ),
        ];
        if !lifecycle.running {
            events.push(exit_event(
                &self.id,
                &self.lifecycle_id,
                lifecycle.exit_code.unwrap_or_default(),
                lifecycle.exit_signal.as_deref(),
            ));
        }
        events
    }

    pub fn input(&self, data: &[u8]) -> Result<(), (&'static str, String)> {
        if !self.is_running() {
            return Err((ERR_SESSION_NOT_RUNNING, "session not running".to_owned()));
        }
        if let Some(failure) = self.input_queue.take_failure() {
            return Err((ERR_IO, failure));
        }
        self.input_queue
            .push(data)
            .map_err(|refusal| (ERR_INPUT_QUEUE_FULL, refusal))
    }

    pub fn place_input(&self, data: &[u8], within: Duration) -> Result<(), (&'static str, String)> {
        if !self.is_running() {
            return Err((ERR_SESSION_NOT_RUNNING, "session not running".to_owned()));
        }
        if let Some(failure) = self.input_queue.take_failure() {
            return Err((ERR_IO, failure));
        }
        let chunk = self
            .input_queue
            .push_chunk(data)
            .map_err(|refusal| (ERR_INPUT_QUEUE_FULL, refusal))?;
        self.input_queue
            .settle_or_withdraw(chunk, within)
            .map_err(|failure| (ERR_IO, failure))
    }

    pub fn resize(
        &self,
        cols: u16,
        rows: u16,
        mut xpixel: u16,
        mut ypixel: u16,
    ) -> Result<bool, String> {
        if cols == 0 || rows == 0 {
            return Err("cols and rows must be > 0".to_owned());
        }
        let _delivery = self.delivery.admit_resize();
        let mut model = self.model.lock().expect("model mutex poisoned");
        let mut cell_width = 0;
        let mut cell_height = 0;
        if xpixel > 0 && ypixel > 0 {
            cell_width = xpixel / cols;
            cell_height = ypixel / rows;
        }
        if cell_width == 0 || cell_height == 0 {
            cell_width = model.cell_width;
            cell_height = model.cell_height;
            if cell_width > 0 && cell_height > 0 {
                xpixel = cols.saturating_mul(cell_width);
                ypixel = rows.saturating_mul(cell_height);
            }
        }
        let changed = model.cols != cols
            || model.rows != rows
            || model.cell_width != cell_width
            || model.cell_height != cell_height
            || model.pixel_width != xpixel
            || model.pixel_height != ypixel;
        if !changed {
            drop(model);
            self.broadcast_subscriber_event(resize_event(&self.id, cols, rows, xpixel, ypixel));
            return Ok(false);
        }
        model.wire.terminal_mut().resize_no_reflow(
            cols,
            rows,
            u32::from(cell_width.max(1)),
            u32::from(cell_height.max(1)),
        )?;
        let placements = model.wire.snapshot_placements();
        let placement_seq = model.seq;
        model.cols = cols;
        model.rows = rows;
        model.cell_width = cell_width;
        model.cell_height = cell_height;
        model.pixel_width = xpixel;
        model.pixel_height = ypixel;
        drop(model);

        let winsize = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: xpixel,
            ws_ypixel: ypixel,
        };
        let master = self.master.lock().expect("master mutex poisoned");
        if let Some(file) = master.as_ref() {
            let rc = unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCSWINSZ, &winsize) };
            if rc != 0 {
                return Err(format!("resize PTY: {}", std::io::Error::last_os_error()));
            }
        }
        drop(master);
        self.broadcast_subscriber_event(resize_event(&self.id, cols, rows, xpixel, ypixel));
        if let Some(placements) = placements {
            self.broadcast_placements(placement_seq, &placements);
        }
        Ok(true)
    }

    pub fn set_theme(&self, theme: &crate::ghostty::Theme) -> Result<(), String> {
        let report = {
            let mut model = self.model.lock().expect("model mutex poisoned");
            model.wire.terminal_mut().set_theme(theme)?;
            model.theme = theme.clone();
            let scheme = theme_color_scheme(theme);
            let report = model.color_scheme_reports && scheme != model.reported_scheme;
            model.reported_scheme = scheme;
            report.then(|| color_scheme_report(scheme).to_vec())
        };
        if let Some(report) = report {
            self.reply_to_program(&report);
        }
        Ok(())
    }

    pub fn read_text(&self, mode: &str, lines: usize) -> Result<Value, String> {
        let model = self.model.lock().expect("model mutex poisoned");
        let mut result = model.wire.read_state();
        result["prompt_expected"] = json!(model.prompt_expected);
        if result["integration_seen"] == false {
            result["at_prompt"] = json!(self.foreground_group() == Some(self.child_pid));
        }
        let mut text = match mode {
            "screen" => model.wire.terminal().viewport_text(model.rows),
            "scrollback" => model.wire.terminal().plain_text(),
            "last" => {
                let block = model.wire.read_block(model.cols, None)?;
                let text = block["output"].as_str().unwrap_or_default().to_owned();
                result["block"] = block;
                text
            }
            _ => return Err(format!("unknown terminal read mode {mode:?}")),
        };
        if mode == "scrollback" && lines > 0 {
            let parts: Vec<_> = text.trim_end_matches('\n').split('\n').collect();
            if parts.len() > lines {
                text = parts[parts.len() - lines..].join("\n");
            }
        }
        result["text"] = json!(text);
        Ok(result)
    }

    pub fn cancel_text_wait(&self, cancelled: &AtomicBool) {
        let _model = self.model.lock().expect("model mutex poisoned");
        cancelled.store(true, Ordering::Release);
        self.text_changed.notify_all();
    }

    pub fn wait_block(&self, params: &Value, cancelled: &AtomicBool) -> Result<Value, String> {
        let until = params["until"].as_str().unwrap_or_default();
        if !matches!(until, "prompt" | "exit" | "bracketed_paste" | "line") {
            return Err(format!("unknown wait condition {until:?}"));
        }
        let after = params["after_block_id"].as_u64();
        let past_prompt = params["past_prompt_block_id"].as_u64();
        let first = params["first_prompt"].as_bool().unwrap_or(false);
        let mut model = self.model.lock().expect("model mutex poisoned");
        loop {
            if cancelled.load(Ordering::Acquire) {
                return Err("wait cancelled".to_owned());
            }
            let state = model.wire.read_state();
            if until == "prompt" {
                if (!first || !model.prompt_expected) && state["integration_seen"] == false {
                    return Err("OSC 133 rule: this shell has no command marks; run --wait and wait --until prompt cannot work here; use send or run without --wait".to_owned());
                }
                if let Some(id) = after {
                    if state["last_block_id"].as_u64().unwrap_or(0) > id {
                        return Ok(json!({"block": model.wire.read_block(model.cols, after)?}));
                    }
                } else if state["at_prompt"] == true
                    && past_prompt.is_none_or(|id| state["prompt_block_id"].as_u64() != Some(id))
                {
                    return Ok(json!({}));
                }
            }
            if until == "line" {
                let after = params["after_line_id"].as_u64().unwrap_or(0);
                let past_prompts = params["past_prompts"].as_u64().unwrap_or(0);
                let tail = usize::try_from(params["tail_lines"].as_u64().unwrap_or(0)).unwrap_or(0);
                if let Some(outcome) =
                    model
                        .wire
                        .line_outcome(model.cols, after, past_prompts, tail)
                {
                    return Ok(outcome);
                }
            }
            if until == "bracketed_paste" && model.wire.terminal().dec_mode(2004) {
                return Ok(json!({}));
            }
            {
                let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
                if !lifecycle.running {
                    return Ok(json!({"exited": true, "exit_code": lifecycle.exit_code}));
                }
            }
            model = self.text_changed.wait(model).expect("model mutex poisoned");
        }
    }

    pub fn screen_snapshot(&self) -> Value {
        let model = self.model.lock().expect("model mutex poisoned");
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        let screen = model.wire.terminal().viewport_vt();
        json!({
            "last_seq": model.seq,
            "cols": model.cols,
            "rows": model.rows,
            "running": lifecycle.running,
            "screen_snapshot": BASE64.encode(screen),
            "screen_text": model.wire.terminal().viewport_text(model.rows),
            "screen_cols": model.cols,
            "screen_rows": model.rows
        })
    }

    pub fn signal(&self, signal: i32) -> Result<(), String> {
        if !self.is_running() {
            return Ok(());
        }
        let shell_close = self.is_shell() && signal == libc::SIGTERM;
        let signal = if shell_close {
            self.signal_processes(libc::SIGHUP)?;
            self.signal_processes(libc::SIGTERM)?;
            libc::SIGHUP
        } else {
            self.signal_processes(signal)?;
            signal
        };
        let deadline = Instant::now()
            + if shell_close {
                SHELL_CLOSE_GRACE
            } else {
                TERMINATE_TIMEOUT
            };
        if signal == libc::SIGTERM && !self.wait_for_exit(SIGTERM_TO_HUP_GRACE) {
            self.publish_escalation(signal, libc::SIGHUP);
            self.signal_processes(libc::SIGHUP)?;
        }
        if !self.wait_for_exit(deadline.saturating_duration_since(Instant::now())) {
            self.publish_escalation(signal, libc::SIGKILL);
            if shell_close {
                eprintln!(
                    "shell close escalated for {}: grace={}ms escalation=SIGKILL",
                    self.id,
                    SHELL_CLOSE_GRACE.as_millis()
                );
            }
            self.signal_processes(libc::SIGKILL)?;
            if !self.wait_for_exit(TERMINATE_TIMEOUT) {
                return Err("timed out waiting for terminal process to exit".to_owned());
            }
        }
        self.signal_processes(libc::SIGKILL)
    }

    fn signal_processes(&self, signal: i32) -> Result<(), String> {
        crate::process::signal_session(self.child_pid, signal)
    }

    pub fn commit(&self) -> Result<Commit, String> {
        let mut ownership = self.ownership.lock().expect("ownership mutex poisoned");
        match &*ownership {
            Ownership::Pending(entry) => write_registry(&self.registry_path, entry)?,
            Ownership::Committed => return Ok(Commit::AlreadyCommitted),
            Ownership::Abandoned => return Ok(Commit::Abandoned),
        }
        *ownership = Ownership::Committed;
        Ok(Commit::Committed)
    }

    pub fn abandon_if_pending(self: &Arc<Self>) {
        {
            let mut ownership = self.ownership.lock().expect("ownership mutex poisoned");
            if !matches!(*ownership, Ownership::Pending(_)) {
                return;
            }
            *ownership = Ownership::Abandoned;
        }
        self.remove();
    }

    fn publish(&self, event: Value) {
        if matches!(
            *self.ownership.lock().expect("ownership mutex poisoned"),
            Ownership::Committed
        ) {
            (self.broadcast)(event);
        }
    }

    pub fn remove(self: &Arc<Self>) {
        if let Err(error) = self.remove_checked() {
            eprintln!("terminal {} cleanup failed: {error}", self.id);
        }
    }

    pub fn mark_removing(&self) {
        self.removing.store(true, Ordering::Release);
    }
    pub fn is_removing(&self) -> bool {
        self.removing.load(Ordering::Acquire)
    }

    pub fn remove_checked(self: &Arc<Self>) -> Result<(), String> {
        self.mark_removing();
        let result = if self.is_running() {
            self.signal(libc::SIGTERM)
        } else if self.reader_finished.load(Ordering::Acquire) {
            Ok(())
        } else {
            self.signal_processes(libc::SIGKILL)
        };
        self.finish_cleanup();
        result
    }

    fn publish_escalation(&self, requested: i32, escalated: i32) {
        let event = json!({"type": "evt", "event": "teardown_escalated", "session_id": self.id,
            "reason": signal_name(requested), "exit_signal": signal_name(escalated)});
        self.broadcast_watch(event.clone());
        self.publish(event);
    }

    fn wait_for_exit(&self, timeout: Duration) -> bool {
        let lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
        if !lifecycle.running {
            return true;
        }
        let (lifecycle, _) = self
            .lifecycle_changed
            .wait_timeout_while(lifecycle, timeout, |state| state.running)
            .expect("lifecycle mutex poisoned");
        !lifecycle.running
    }

    pub fn is_running(&self) -> bool {
        self.lifecycle
            .lock()
            .expect("lifecycle mutex poisoned")
            .running
    }

    fn reply_to_program(&self, data: &[u8]) {
        if let Err(refusal) = self.input_queue.push(data) {
            eprintln!("terminal {} dropped a terminal reply: {refusal}", self.id);
        }
    }

    fn start_input_writer(&self, master: File) -> Result<(), String> {
        start_writer(
            &self.id,
            Arc::clone(&self.input_queue),
            master,
            Arc::clone(&self.quiesce),
        )
    }

    fn read_until_closed(&self, reader: &mut File) {
        let mut buffer = vec![0_u8; READ_BUFFER_BYTES];
        let mut last_emit = None;
        loop {
            if self
                .quiesce
                .wait_readable(reader.as_raw_fd(), || self.parser_at_ground())
                .is_err()
            {
                return;
            }
            let first = match reader.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) => read,
                Err(error)
                    if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) =>
                {
                    continue;
                }
                Err(_) => return,
            };
            let read_at = SystemTime::now();
            let mut closing_read_at = read_at;
            let admission = self.delivery.admit_output();
            let mut batch = OutputBatch::start(&buffer[..first], Instant::now(), last_emit);
            let open = self.gather(reader, &mut buffer, &mut batch, &mut closing_read_at);
            self.observe_output(batch.bytes(), read_at, closing_read_at, &admission);
            drop(admission);
            last_emit = Some(Instant::now());
            if !open {
                return;
            }
        }
    }

    fn gather(
        &self,
        reader: &mut File,
        buffer: &mut [u8],
        batch: &mut OutputBatch,
        closing_read_at: &mut SystemTime,
    ) -> bool {
        while let Some(wait) = batch.wait(Instant::now()) {
            match self.quiesce.readable_within(reader.as_raw_fd(), wait) {
                Ok(true) => {}
                Ok(false) => return true,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
            match reader.read(buffer) {
                Ok(0) => return false,
                Ok(read) => {
                    *closing_read_at = SystemTime::now();
                    batch.push(&buffer[..read]);
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
                Err(_) => return false,
            }
        }
        true
    }

    fn parser_at_ground(&self) -> bool {
        self.model
            .lock()
            .expect("model mutex poisoned")
            .wire
            .terminal()
            .at_ground()
    }

    fn observe_output(
        &self,
        data: &[u8],
        read_at: SystemTime,
        closing_read_at: SystemTime,
        admission: &OutputAdmission<'_>,
    ) {
        let _delivery = admission.delivery();
        let signal_order = self
            .signal_order
            .lock()
            .expect("signal order mutex poisoned");
        let (
            first_seq,
            seq,
            wire,
            placements,
            resync,
            responses,
            program_statuses,
            observations,
            titles,
        ) = {
            let mut model = self.model.lock().expect("model mutex poisoned");
            let (queries, complete_queries) = model.queries.scan(data);
            track_color_scheme_reports(&complete_queries, &mut model.color_scheme_reports);
            let mut responses = queries.replies_before_feed(&model.theme);
            let feed = model.wire.feed(data);
            self.text_changed.notify_all();
            let drained = model.wire.terminal_mut().drain_responses();
            responses.extend(queries.replies_after_feed(model.wire.terminal(), &drained));
            let reports = model.wire.terminal_mut().drain_program_status();
            let program_statuses = model.signals.observe_program_status(&reports);
            let observations = model.signals.observe(data, || {
                self.foreground_group().map(|pgid| {
                    let foreign = pgid != self.child_pid;
                    (
                        foreign,
                        if foreign {
                            crate::title::process_name(pgid)
                        } else {
                            String::new()
                        },
                    )
                })
            });
            let first_seq = model.seq.wrapping_add(1);
            let events = u32::try_from(feed.wire.len().div_ceil(OUTPUT_EVENT_MAX_BYTES).max(1))
                .expect("output event count fits u32");
            model.seq = model.seq.wrapping_add(events);
            (
                first_seq,
                model.seq,
                feed.wire,
                feed.placements,
                feed.resync,
                responses,
                program_statuses,
                observations,
                model.signals.take_title_changes(),
            )
        };
        for status in program_statuses {
            self.publish_state(status.claim, &status.detail, status.source, closing_read_at);
        }
        for observation in observations {
            self.publish_state(
                observation.claim,
                &observation.detail,
                observation.source,
                read_at,
            );
        }
        for title in titles {
            self.publish_title(&title);
        }
        drop(signal_order);
        if !responses.is_empty() {
            self.reply_to_program(&responses);
        }
        let mut output_seq = first_seq;
        for chunk in wire.chunks(OUTPUT_EVENT_MAX_BYTES) {
            self.broadcast_output(output_seq, chunk);
            output_seq = output_seq.wrapping_add(1);
        }
        if let Some(placements) = placements {
            self.broadcast_placements(seq, &placements);
        }
        if let Some(reason) = resync {
            self.force_resync(reason);
        }
    }

    fn broadcast_output(&self, seq: u32, data: &[u8]) {
        let mut subscribers = self.subscribers.lock().expect("subscribers mutex poisoned");
        if subscribers.is_empty() {
            return;
        }
        let line = Line::encode(&output_event(&self.id, seq, &BASE64.encode(data)));
        self.offer_subscribers(&mut subscribers, &line);
    }

    fn offer_subscribers(&self, subscribers: &mut HashMap<String, Subscriber>, line: &Line) {
        subscribers.retain(|id, subscriber| match subscriber.sender.offer(line) {
            Ok(()) => true,
            Err(refused) => {
                if let Refused::Full { .. } = refused {
                    eprintln!(
                        "PTY host dropped subscriber {id} of terminal {}: {refused}",
                        self.id
                    );
                }
                let _ = subscriber.shutdown.shutdown(std::net::Shutdown::Both);
                false
            }
        });
    }

    fn broadcast_placements(&self, seq: u32, placements: &[crate::ghostty::KittyPlacement]) {
        self.broadcast_subscriber_event(kitty_placements_event(&self.id, seq, placements));
    }

    fn force_resync(&self, reason: &str) {
        let line = Line::encode(&desync_event(&self.id, reason));
        let mut subscribers = self.subscribers.lock().expect("subscribers mutex poisoned");
        for (_, subscriber) in subscribers.drain() {
            if subscriber.sender.offer(&line).is_err() || !subscriber.sender.close_after_queued() {
                let _ = subscriber.shutdown.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn broadcast_subscriber_event(&self, event: Value) {
        let mut subscribers = self.subscribers.lock().expect("subscribers mutex poisoned");
        self.offer_subscribers(&mut subscribers, &Line::encode(&event));
    }

    pub fn kitty_image(&self, image_id: u32) -> Option<crate::ghostty::KittyImage> {
        self.model
            .lock()
            .expect("model mutex poisoned")
            .wire
            .kitty_image(image_id)
    }

    fn title_event(&self, title: &str) -> Value {
        title_event(&self.id, &self.lifecycle_id, title)
    }

    fn publish_title(&self, title: &str) {
        let event = self.title_event(title);
        self.broadcast_watch(event.clone());
        self.publish(event);
    }

    fn publish_state(&self, claim: &str, detail: &str, source: &'static str, read_at: SystemTime) {
        let observed_at = rfc3339(read_at);
        {
            let mut lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
            lifecycle.state.clear();
            lifecycle.state.push_str(claim);
            lifecycle.state_detail.clear();
            lifecycle.state_detail.push_str(detail);
            lifecycle.state_source = source;
            lifecycle.state_observed_at.clone_from(&observed_at);
        }
        let event = state_event(
            &self.id,
            &self.lifecycle_id,
            claim,
            detail,
            source,
            &observed_at,
        );
        self.broadcast_watch(event.clone());
        self.publish(event);
    }

    fn start_exit_drain(self: &Arc<Self>) {
        if self.exit_seen.swap(true, Ordering::AcqRel) {
            return;
        }
        let drained = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name("pty-exit-drain".to_owned())
            .stack_size(128 * 1024)
            .spawn(move || {
                thread::sleep(EXIT_DRAIN_GRACE);
                drained.exit_grace_over.store(true, Ordering::Release);
                wake_child_reaper();
            });
        if spawned.is_err() {
            self.exit_grace_over.store(true, Ordering::Release);
            wake_child_reaper();
        }
    }

    fn mark_exited(self: &Arc<Self>, (exit_code, signal): ChildExit) {
        {
            let mut lifecycle = self.lifecycle.lock().expect("lifecycle mutex poisoned");
            if !lifecycle.running {
                return;
            }
            lifecycle.running = false;
            lifecycle.exit_code = Some(exit_code);
            lifecycle.exit_signal.clone_from(&signal);
        }
        self.lifecycle_changed.notify_all();
        {
            let _model = self.model.lock().expect("model mutex poisoned");
            self.text_changed.notify_all();
        }
        let event = exit_event(&self.id, &self.lifecycle_id, exit_code, signal.as_deref());
        self.broadcast_watch(event.clone());
        self.publish(event);
        if self.connections.load(Ordering::Acquire) == 0 {
            self.schedule_cleanup();
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn broadcast_watch(&self, event: Value) {
        let mut watchers = self.watchers.lock().expect("watchers mutex poisoned");
        let line = Line::encode(&event);
        watchers.retain(|id, sender| match sender.offer(&line) {
            Ok(()) => true,
            Err(refused) => {
                if let Refused::Full { .. } = refused {
                    eprintln!(
                        "PTY host dropped watcher {id} of terminal {}: {refused}",
                        self.id
                    );
                }
                false
            }
        });
    }

    fn schedule_cleanup(self: &Arc<Self>) {
        if self.cleanup_scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let session = Arc::clone(self);
        let _ = thread::Builder::new()
            .name(format!("pty-cleanup-{}", self.id))
            .stack_size(64 * 1024)
            .spawn(move || {
                thread::sleep(EXITED_SESSION_TTL);
                if session.connections.load(Ordering::Acquire) == 0 && !session.is_running() {
                    session.finish_cleanup();
                } else {
                    session.cleanup_scheduled.store(false, Ordering::Release);
                }
            });
    }

    fn finish_cleanup(&self) {
        if self.cleaned.swap(true, Ordering::AcqRel) {
            return;
        }
        self.master.lock().expect("master mutex poisoned").take();
        self.input_queue.stop();
        let mut subscribers = self.subscribers.lock().expect("subscribers mutex poisoned");
        for (_, subscriber) in subscribers.drain() {
            if !subscriber.sender.close_after_queued() {
                let _ = subscriber.shutdown.shutdown(std::net::Shutdown::Both);
            }
        }
        drop(subscribers);
        let _ = fs::remove_file(&self.registry_path);
        if !self.cleanup_dir.is_empty() {
            let _ = fs::remove_dir_all(&self.cleanup_dir);
        }
        self.reaper.collect();
        (self.cleanup)(self.id.clone());
    }

    pub(crate) fn is_shell(&self) -> bool {
        self.agent.eq_ignore_ascii_case("shell")
    }

    fn foreground_group(&self) -> Option<libc::pid_t> {
        let master = self.master.lock().expect("master mutex poisoned");
        let file = master.as_ref()?;
        let mut pgid: libc::pid_t = 0;
        if unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCGPGRP, &raw mut pgid) } != 0
            || pgid <= 0
        {
            return None;
        }
        Some(pgid)
    }

    pub(crate) fn poll_shell_foreground(&self) {
        let Some(foreground) = self.foreground_group() else {
            return;
        };
        let _signal_order = self
            .signal_order
            .lock()
            .expect("signal order mutex poisoned");
        let (observations, title) = {
            let mut model = self.model.lock().expect("model mutex poisoned");
            let before = model.signals.title.title();
            let name = if foreground != self.child_pid && model.signals.title.needs_process_name() {
                crate::title::process_name(foreground)
            } else {
                String::new()
            };
            model
                .signals
                .title
                .poll(foreground != self.child_pid, &name);
            let title = model.signals.title.title();
            let title = (title != before).then_some(title);
            let cleared = model.signals.follow_foreground(self.child_pid, foreground);
            let heartbeat = model.signals.observe_shell_poll(self.child_pid, foreground);
            (
                cleared.into_iter().chain(heartbeat).collect::<Vec<_>>(),
                title,
            )
        };
        for observation in observations {
            self.publish_state(
                observation.claim,
                &observation.detail,
                observation.source,
                SystemTime::now(),
            );
        }
        if let Some(title) = title {
            self.publish_title(&title);
        }
    }
}

fn clone_master(master: &File) -> Result<File, String> {
    master
        .try_clone()
        .map_err(|error| format!("clone PTY master: {error}"))
}

fn start_reader(session: Arc<Session>, mut reader: File) -> Result<(), String> {
    session.quiesce.enter();
    let quiesce = Arc::clone(&session.quiesce);
    thread::Builder::new()
        .name(format!("pty-read-{}", session.id))
        .stack_size(READER_STACK_BYTES)
        .spawn(move || {
            session.read_until_closed(&mut reader);
            drop(reader);
            session.reader_finished.store(true, Ordering::Release);
            session.quiesce.leave();
            wake_child_reaper();
        })
        .map(|_| ())
        .map_err(|error| {
            quiesce.leave();
            format!("start PTY reader: {error}")
        })
}

fn wake_child_reaper() {
    if unsafe { libc::kill(libc::getpid(), libc::SIGCHLD) } != 0 {
        eprintln!(
            "PTY host child reaper wake failed: {}",
            std::io::Error::last_os_error()
        );
    }
}

fn reap_children(shared: &ChildReaperShared) {
    let signals = sigchld_set();
    loop {
        let mut signal = 0;
        let result = unsafe { libc::sigwait(&raw const signals, &raw mut signal) };
        if result != 0 {
            eprintln!(
                "PTY host child reaper signal wait failed: {}",
                std::io::Error::from_raw_os_error(result)
            );
            return;
        }
        let _reaping = shared.reaping.lock().expect("child reaper gate poisoned");
        reap_registered_children(shared);
    }
}

fn reap_registered_children(shared: &ChildReaperShared) {
    let sessions = shared
        .sessions
        .lock()
        .expect("child reaper mutex poisoned")
        .iter()
        .map(|(pid, session)| (*pid, session.upgrade()))
        .collect::<Vec<_>>();
    for (pid, session) in sessions {
        let exit = match exited_child(pid) {
            Ok(Some(exit)) => exit,
            Ok(None) => continue,
            Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
                forget_child(shared, pid);
                if let Some(session) = session
                    && session.is_running()
                {
                    eprintln!("PTY host child {pid} was reaped outside the host reaper");
                    session.mark_exited((1, None));
                }
                continue;
            }
            Err(error) => {
                eprintln!("PTY host child {pid} exit check failed: {error}");
                continue;
            }
        };
        let Some(session) = session else {
            release_child(shared, pid);
            continue;
        };
        let released = session.cleaned.load(Ordering::Acquire);
        if released
            || session.reader_finished.load(Ordering::Acquire)
            || session.exit_grace_over.load(Ordering::Acquire)
        {
            session.mark_exited(exit);
        } else {
            session.start_exit_drain();
        }
        if released {
            release_child(shared, pid);
        }
    }
}

const CLD_EXITED: i32 = 1;

fn exited_child(pid: i32) -> std::io::Result<Option<ChildExit>> {
    let mut info = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            pid.cast_unsigned(),
            &raw mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    #[cfg(target_os = "linux")]
    let (reported_pid, status) = unsafe { (info.si_pid(), info.si_status()) };
    #[cfg(not(target_os = "linux"))]
    let (reported_pid, status) = (info.si_pid, info.si_status);
    if reported_pid != pid {
        return Ok(None);
    }
    Ok(Some(if info.si_code == CLD_EXITED {
        (status, None)
    } else {
        (128 + status, Some(signal_name(status).to_owned()))
    }))
}

fn release_child(shared: &ChildReaperShared, pid: i32) {
    let mut status = 0;
    if unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) } != pid {
        eprintln!(
            "PTY host child {pid} reap failed: {}",
            std::io::Error::last_os_error()
        );
    }
    forget_child(shared, pid);
}

fn forget_child(shared: &ChildReaperShared, pid: i32) {
    shared
        .sessions
        .lock()
        .expect("child reaper mutex poisoned")
        .remove(&pid);
}

fn sigchld_set() -> libc::sigset_t {
    let mut signals = unsafe { std::mem::zeroed::<libc::sigset_t>() };
    unsafe {
        libc::sigemptyset(&raw mut signals);
        libc::sigaddset(&raw mut signals, libc::SIGCHLD);
    }
    signals
}

fn block_sigchld() -> Result<(), String> {
    // macOS ignores SIGCHLD by default, but sigwait only receives a blocked
    // signal with a caught disposition.
    let handler = note_sigchld as *const () as libc::sighandler_t;
    if unsafe { libc::signal(libc::SIGCHLD, handler) } == libc::SIG_ERR {
        return Err(format!(
            "install SIGCHLD disposition: {}",
            std::io::Error::last_os_error()
        ));
    }
    let signals = sigchld_set();
    let result =
        unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &raw const signals, std::ptr::null_mut()) };
    if result != 0 {
        return Err(format!(
            "block SIGCHLD: {}",
            std::io::Error::from_raw_os_error(result)
        ));
    }
    Ok(())
}

extern "C" fn note_sigchld(_: libc::c_int) {}

fn unblock_sigchld() -> std::io::Result<()> {
    let signals = sigchld_set();
    if unsafe { libc::sigprocmask(libc::SIG_UNBLOCK, &raw const signals, std::ptr::null_mut()) }
        != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn abort_spawn(session: &Session) {
    let _ = session.signal_processes(libc::SIGKILL);
    let mut status = 0;
    loop {
        let result = unsafe { libc::waitpid(session.child_pid, &raw mut status, 0) };
        if result == session.child_pid
            || result < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted
        {
            break;
        }
    }
    session.finish_cleanup();
    let _ = fs::remove_file(format!("{}.tmp", session.registry_path));
}

fn spawn_attempts(
    attempts: &[PreparedLaunchAttempt],
    cols: u16,
    rows: u16,
) -> Result<(File, i32, usize), String> {
    let mut failures = Vec::new();
    for (index, attempt) in attempts.iter().enumerate() {
        match spawn_attempt(attempt, cols, rows) {
            Ok((master, pid)) => return Ok((master, pid, index)),
            Err(error) => failures.push(format!("{}: {error}", attempt.executable)),
        }
    }
    Err(format!(
        "all prepared launch attempts failed: {}",
        failures.join("; ")
    ))
}

fn spawn_attempt(
    attempt: &PreparedLaunchAttempt,
    cols: u16,
    rows: u16,
) -> Result<(File, i32), String> {
    if attempt.executable.trim().is_empty() {
        return Err("empty executable".to_owned());
    }
    let mut winsize = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let mut master_fd: RawFd = -1;
    let mut slave_fd: RawFd = -1;
    if unsafe {
        libc::openpty(
            &raw mut master_fd,
            &raw mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut winsize,
        )
    } != 0
    {
        return Err(format!("openpty: {}", std::io::Error::last_os_error()));
    }

    let master = unsafe { File::from_raw_fd(master_fd) };
    let slave = unsafe { File::from_raw_fd(slave_fd) };
    spawn_with_files(attempt, master, slave)
}

fn spawn_with_files(
    attempt: &PreparedLaunchAttempt,
    master: File,
    slave: File,
) -> Result<(File, i32), String> {
    set_cloexec(master.as_raw_fd(), true)?;
    set_cloexec(slave.as_raw_fd(), true)?;
    let stdout_fd = unsafe { libc::dup(slave.as_raw_fd()) };
    let stderr_fd = unsafe { libc::dup(slave.as_raw_fd()) };
    if stdout_fd < 0 || stderr_fd < 0 {
        if stdout_fd >= 0 {
            unsafe { libc::close(stdout_fd) };
        }
        if stderr_fd >= 0 {
            unsafe { libc::close(stderr_fd) };
        }
        return Err(format!(
            "duplicate PTY slave: {}",
            std::io::Error::last_os_error()
        ));
    }
    let stdout = unsafe { File::from_raw_fd(stdout_fd) };
    let stderr = unsafe { File::from_raw_fd(stderr_fd) };
    set_cloexec(stdout.as_raw_fd(), true)?;
    set_cloexec(stderr.as_raw_fd(), true)?;

    let mut command = Command::new(&attempt.executable);
    if let Some(arg0) = attempt.args.first() {
        command.arg0(arg0);
    }
    command.args(attempt.args.iter().skip(1));
    command.current_dir(&attempt.cwd);
    command.env_clear();
    for entry in &attempt.env {
        if let Some((key, value)) = entry.split_once('=') {
            command.env(key, value);
        }
    }
    unsafe {
        command.stdin(Stdio::from(slave));
        command.stdout(Stdio::from(stdout));
        command.stderr(Stdio::from(stderr));
        command.pre_exec(|| {
            unblock_sigchld()?;
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(libc::STDIN_FILENO, libc::c_ulong::from(libc::TIOCSCTTY), 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command
        .spawn()
        .map_err(|error| format!("spawn {}: {error}", attempt.executable))?;
    let pid = i32::try_from(child.id()).map_err(|_| "child pid does not fit i32".to_owned())?;
    drop(child);
    Ok((master, pid))
}

fn cleanup_unused_attempts(attempts: &[PreparedLaunchAttempt], keep: usize) {
    for (index, attempt) in attempts.iter().enumerate() {
        if index != keep && !attempt.cleanup_dir.is_empty() {
            let _ = fs::remove_dir_all(&attempt.cleanup_dir);
        }
    }
}

fn write_registry(path: &str, entry: &RegistryEntry) -> Result<(), String> {
    let parent = std::path::Path::new(path)
        .parent()
        .ok_or_else(|| format!("registry has no parent: {path}"))?;
    fs::create_dir_all(parent).map_err(|error| format!("create registry directory: {error}"))?;
    let payload =
        serde_json::to_vec_pretty(entry).map_err(|error| format!("encode registry: {error}"))?;
    let temporary = format!("{path}.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(|error| format!("write registry: {error}"))?;
    file.write_all(&payload)
        .map_err(|error| format!("write registry: {error}"))?;
    drop(file);
    fs::rename(&temporary, path).map_err(|error| format!("publish registry: {error}"))
}

fn add_exit_fields(result: &mut Value, lifecycle: &Lifecycle) {
    if let Some(exit_code) = lifecycle.exit_code {
        result["exit_code"] = json!(exit_code);
    }
    if let Some(signal) = lifecycle.exit_signal.as_ref() {
        result["exit_signal"] = Value::String(signal.clone());
    }
}

pub fn parse_signal(value: &str) -> i32 {
    match value.trim().to_ascii_uppercase().as_str() {
        "SIGINT" | "INT" => libc::SIGINT,
        "SIGHUP" | "HUP" => libc::SIGHUP,
        "SIGKILL" | "KILL" => libc::SIGKILL,
        _ => libc::SIGTERM,
    }
}

fn signal_name(signal: i32) -> &'static str {
    match signal {
        libc::SIGINT => "SIGINT",
        libc::SIGHUP => "SIGHUP",
        libc::SIGKILL => "SIGKILL",
        libc::SIGTERM => "SIGTERM",
        _ => "SIGNAL",
    }
}

fn unix_timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn integration_expected(attempt: &crate::protocol::PreparedLaunchAttempt) -> bool {
    let disabled = attempt.env.iter().any(|entry| {
        entry
            .strip_prefix("ATTN_NO_SHELL_INTEGRATION=")
            .is_some_and(|value| !value.is_empty())
    });
    let name = std::path::Path::new(&attempt.shell_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    !disabled && matches!(name, "fish" | "zsh" | "bash")
}

#[cfg(test)]
mod delivery_order_tests {
    use std::sync::mpsc;
    use std::sync::{Arc, TryLockError};
    use std::thread;

    use super::DeliveryGate;
    use crate::boundary::safe_boundary;

    #[test]
    fn paused_fragment_crosses_the_boundary_without_blocking_resize() {
        let gate = Arc::new(DeliveryGate::new());
        let resize_gate = Arc::clone(&gate);
        let (attempted_tx, attempted_rx) = mpsc::sync_channel(0);
        let (events_tx, events_rx) = mpsc::channel();
        let output = gate.admit_output();
        let fragment = b"\x1b[6";
        assert_eq!(safe_boundary(fragment), 0);

        let resize_events = events_tx.clone();
        let resize = thread::spawn(move || {
            attempted_tx.send(()).unwrap();
            let _delivery = resize_gate.admit_resize();
            resize_events.send("resize").unwrap();
        });
        attempted_rx.recv().unwrap();
        assert!(matches!(
            gate.admission.try_lock(),
            Err(TryLockError::WouldBlock)
        ));

        let delivery = output.delivery();
        events_tx.send("output").unwrap();
        drop(delivery);
        drop(output);
        resize.join().unwrap();

        assert_eq!(events_rx.recv().unwrap(), "output");
        assert_eq!(events_rx.recv().unwrap(), "resize");
    }
}
