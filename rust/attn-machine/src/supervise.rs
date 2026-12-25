//! Keeps children running: starts them, waits for them, starts them again after a longer and longer wait, and gives up on
//! one that never stays connected.

mod exec;

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::clock::FuncTimer;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, filepath};
use attn_rt::{BoxFuture, CancelCtx, Clock, Lifetime, files};
use tokio::sync::{Mutex, Notify, watch};

pub use exec::{ExecProcess, describe, exit_of, start_command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesiredState {
    Running,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Connected,
    Backoff,
    Stopped,
    Parked,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Starting => "starting",
            Phase::Connected => "connected",
            Phase::Backoff => "backoff",
            Phase::Stopped => "stopped",
            Phase::Parked => "parked",
        }
    }
}

pub const RESTART_BACKOFF: [Duration; 8] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(30),
];

// Plugin starts take 20–30 ms on an idle machine. On a loaded desktop, four starts in a row passed 5 s and were killed before
// they connected. In a landing gate, a start took 25 s (2026-12-21).
pub const START_DEADLINE: Duration = Duration::from_mins(1);

pub const DISCONNECT_GRACE: Duration = Duration::from_secs(5);

pub const STABLE_CONNECTION: Duration = Duration::from_mins(1);

pub const GIVE_UP_AFTER: usize = 10;

const TIMER_RESTART: &str = "supervise-restart";
const TIMER_START_DEADLINE: &str = "supervise-start-deadline";
const TIMER_DISCONNECT_GRACE: &str = "supervise-disconnect-grace";
const TIMER_STABLE: &str = "supervise-stable";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exit {
    pub at: Option<SystemTime>,
    pub exit_code: Option<i32>,
    pub signal: String,
    pub error: String,
}

impl std::fmt::Display for Exit {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(at) = self.at {
            write!(to, "{}: ", golang::rfc3339(at))?;
        }
        match (self.error.trim(), &self.signal[..], self.exit_code) {
            ("", "", None) => to.write_str("process exited"),
            ("", "", Some(code)) => write!(to, "exit code {code}"),
            ("", signal, _) => write!(to, "signal {signal}"),
            (error, ..) => to.write_str(error),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub desired: DesiredState,
    pub phase: Phase,
    pub generation: u64,
    pub running: bool,
    pub restart_attempt: usize,
    pub started_at: Option<SystemTime>,
    pub connected_at: Option<SystemTime>,
    pub next_restart_at: Option<SystemTime>,
    pub parked_at: Option<SystemTime>,
    pub last_exit: Option<Exit>,
}

impl Snapshot {
    pub fn connected(&self) -> bool {
        self.phase == Phase::Connected
    }
}

/// A child that was given up on, as it was kept over a restart of the daemon.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Park {
    pub parked_at: Option<SystemTime>,
    pub restart_attempt: usize,
    pub last_exit: Option<Exit>,
}

pub trait Process: Send + Sync {
    /// Called once.
    fn wait(&self) -> BoxFuture<Exit>;
    /// Does not wait for the process to end.
    fn kill(&self) -> Result<(), String>;
}

pub struct StartRequest {
    pub name: String,
    pub generation: u64,
    pub log: Option<File>,
}

pub type StartFunc =
    Arc<dyn Fn(StartRequest) -> BoxFuture<Result<Arc<dyn Process>, String>> + Send + Sync>;

pub struct Options {
    pub clock: Clock,
    /// The folder of one log for each child. Without it, children have no log.
    pub log_dir: Option<String>,
    pub on_change: Option<Arc<dyn Fn(String) -> BoxFuture<()> + Send + Sync>>,
    pub on_give_up: Option<Arc<dyn Fn(String, Snapshot) -> BoxFuture<()> + Send + Sync>>,
    pub logf: Arc<dyn Fn(String) + Send + Sync>,
    /// A child counts as connected once it starts, for children with no connection to make, so only exits before
    /// STABLE_CONNECTION count against it.
    pub connected_on_start: bool,
}

struct Child {
    start: Option<StartFunc>,
    desired: DesiredState,
    phase: Phase,
    generation: u64,
    process: Option<Arc<dyn Process>>,
    restart_attempt: usize,
    started_at: Option<SystemTime>,
    connected_at: Option<SystemTime>,
    next_restart_at: Option<SystemTime>,
    parked_at: Option<SystemTime>,
    last_exit: Option<Exit>,
    overdue: Option<String>,
    /// Closed once the process has ended and that was taken in.
    exited: Option<watch::Receiver<()>>,
    restart_timer: Option<FuncTimer>,
    disconnect_timer: Option<FuncTimer>,
    stability_timer: Option<FuncTimer>,
}

impl Child {
    fn new(start: Option<StartFunc>) -> Child {
        Child {
            start,
            desired: DesiredState::Running,
            phase: Phase::Starting,
            generation: 0,
            process: None,
            restart_attempt: 0,
            started_at: None,
            connected_at: None,
            next_restart_at: None,
            parked_at: None,
            last_exit: None,
            overdue: None,
            exited: None,
            restart_timer: None,
            disconnect_timer: None,
            stability_timer: None,
        }
    }

    /// The process that the generation runs, while it is still wanted.
    fn running(&self, generation: u64) -> Option<&Arc<dyn Process>> {
        let wanted = generation == self.generation && self.desired == DesiredState::Running;
        self.process.as_ref().filter(|_| wanted)
    }

    fn stop_timers(&mut self) {
        self.restart_timer = None;
        self.disconnect_timer = None;
        self.stability_timer = None;
    }

    fn last_exit_detail(&self) -> String {
        let exit = self.last_exit.as_ref();
        exit.map_or("no exit recorded".into(), Exit::to_string)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            desired: self.desired,
            phase: self.phase,
            generation: self.generation,
            running: self.process.is_some(),
            restart_attempt: self.restart_attempt,
            started_at: self.started_at,
            connected_at: self.connected_at,
            next_restart_at: self.next_restart_at,
            parked_at: self.parked_at,
            last_exit: self.last_exit.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuperviseError {
    /// The child was given up on, and the caller did not ask to revive it.
    Parked,
    Failed(String),
}

impl std::fmt::Display for SuperviseError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(match self {
            SuperviseError::Parked => "supervise: child is parked",
            SuperviseError::Failed(why) => why,
        })
    }
}

impl std::error::Error for SuperviseError {}

impl From<String> for SuperviseError {
    fn from(why: String) -> SuperviseError {
        SuperviseError::Failed(why)
    }
}

#[derive(Default)]
struct State {
    children: HashMap<String, Child>,
    shutdown: bool,
}

/// The lock is held while a child starts, so whoever asks about a child or stops it meanwhile sees the start's outcome.
#[derive(Clone)]
pub struct Supervisor(Arc<Inner>);

struct Inner {
    options: Options,
    /// Its own, which nobody ends or waits for: a child may outlive the daemon that waits for it, and a stop of the daemon
    /// that waited for its children would wait for ever.
    life: Lifetime,
    state: Mutex<State>,
    changed: Notify,
}

impl Supervisor {
    /// Call it on a runtime thread. Shut it down before the daemon ends: nothing else stops the children.
    pub fn new(options: Options) -> Supervisor {
        Supervisor(Arc::new(Inner {
            options,
            life: Lifetime::new(),
            state: Mutex::default(),
            changed: Notify::new(),
        }))
    }

    /// Runs to its end even when the caller stops waiting for it.
    async fn whole<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        work: impl FnOnce(Supervisor) -> F,
    ) -> T {
        crate::whole(&self.0.life, "supervise", work(self.clone())).await
    }

    /// Starts the child unless it runs or waits to start again. One that was given up on gets a new chance.
    pub async fn ensure(&self, name: &str, start: StartFunc) -> Result<(), SuperviseError> {
        let name = name.to_string();
        self.whole(|s| async move { s.start_missing(name, start, true).await })
            .await
    }

    pub async fn ensure_unless_parked(
        &self,
        name: &str,
        start: StartFunc,
    ) -> Result<(), SuperviseError> {
        let name = name.to_string();
        self.whole(|s| async move { s.start_missing(name, start, false).await })
            .await
    }

    pub async fn adopt_parked(&self, name: &str, park: Park) -> Result<(), String> {
        validate_name(name)?;
        let mut state = self.0.state.lock().await;
        let quoted = golang::quote(name);
        if state.shutdown {
            return Err(format!(
                "supervise: supervisor is shut down, cannot adopt {quoted}"
            ));
        }
        if state.children.contains_key(name) {
            return Err(format!(
                "supervise: child {quoted} is already supervised, so a persisted park cannot be adopted onto it"
            ));
        }
        let child = Child {
            phase: Phase::Parked,
            parked_at: park.parked_at,
            restart_attempt: park.restart_attempt,
            last_exit: park.last_exit,
            ..Child::new(None)
        };
        state.children.insert(name.into(), child);
        Ok(())
    }

    async fn start_missing(
        &self,
        name: String,
        start: StartFunc,
        revive: bool,
    ) -> Result<(), SuperviseError> {
        validate_name(&name)?;
        let mut state = self.0.state.lock().await;
        if state.shutdown {
            let name = golang::quote(&name);
            return Err(format!("supervise: supervisor is shut down, cannot start {name}").into());
        }
        let fresh = || Child::new(None);
        let child = state.children.entry(name.clone()).or_insert_with(fresh);
        child.start = Some(start);
        child.desired = DesiredState::Running;
        if child.process.is_some() || child.restart_timer.is_some() {
            return Ok(());
        }
        if child.phase == Phase::Parked {
            if !revive {
                return Err(SuperviseError::Parked);
            }
            child.restart_attempt = 0;
        }
        let started = self.spawn(&name, child).await;
        let snapshot = child.snapshot();
        drop(state);
        self.report(name, snapshot).await;
        started.map_err(SuperviseError::Failed)
    }

    /// Ends the running process, waits until it is gone, and starts the child anew. Returns the new generation.
    pub async fn restart(&self, name: &str, start: StartFunc) -> Result<u64, String> {
        let name = name.to_string();
        self.whole(|s| async move { s.replace(name, start).await })
            .await
    }

    async fn replace(&self, name: String, start: StartFunc) -> Result<u64, String> {
        validate_name(&name)?;
        let mut state = self.0.state.lock().await;
        if state.shutdown {
            let name = golang::quote(&name);
            return Err(format!(
                "supervise: supervisor is shut down, cannot restart {name}"
            ));
        }
        let fresh = || Child::new(None);
        let child = state.children.entry(name.clone()).or_insert_with(fresh);
        child.start = Some(start);
        child.desired = DesiredState::Running;
        child.restart_attempt = 0;
        child.connected_at = None;
        child.parked_at = None;
        child.stop_timers();
        if let Some(previous) = child.process.clone() {
            child.generation += 1;
            child.phase = Phase::Starting;
            let (generation, exited) = (child.generation, child.exited.clone());
            drop(state);
            self.notify(&name).await;
            let _ = previous.kill();
            if let Some(mut exited) = exited {
                while exited.changed().await.is_ok() {}
            }
            state = self.0.state.lock().await;
            let shutdown = state.shutdown;
            let child = state.children.get_mut(&name);
            let still = child.filter(|child| !shutdown && child.running(generation).is_some());
            let Some(child) = still else {
                return Err(format!(
                    "supervise: {} was stopped while it restarted",
                    golang::quote(&name)
                ));
            };
            child.process = None;
        }
        let Some(child) = state.children.get_mut(&name) else {
            unreachable!("nothing removes a child");
        };
        let started = self.spawn(&name, child).await;
        let generation = child.generation;
        drop(state);
        self.notify(&name).await;
        started.map(|()| generation)
    }

    pub async fn await_connected(
        &self,
        ctx: &CancelCtx,
        name: &str,
        generation: u64,
    ) -> Result<(), String> {
        let quoted = golang::quote(name);
        loop {
            let changed = self.0.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let state = self.0.state.lock().await;
                let child = state.children.get(name);
                let Some(child) = child.filter(|c| c.desired == DesiredState::Running) else {
                    return Err(format!("{quoted} was stopped before it connected"));
                };
                if child.generation != generation {
                    return Err(format!("{quoted} was restarted again before it connected"));
                }
                if child.phase == Phase::Connected {
                    return Ok(());
                }
                if child.process.is_none() {
                    let exit = child.last_exit_detail();
                    return Err(format!("{quoted} exited before it connected: {exit}"));
                }
            }
            let waited = ctx.wait(changed).await;
            waited.map_err(|ended| format!("{quoted} did not connect: {ended}"))?;
        }
    }

    pub async fn stop(&self, name: &str) {
        let name = name.to_string();
        self.whole(|s| async move { s.end(&name).await }).await;
    }

    async fn end(&self, name: &str) {
        let mut state = self.0.state.lock().await;
        let Some(child) = state.children.get_mut(name) else {
            return;
        };
        child.desired = DesiredState::Stopped;
        child.phase = Phase::Stopped;
        child.restart_attempt = 0;
        child.generation += 1;
        child.connected_at = None;
        child.next_restart_at = None;
        child.parked_at = None;
        child.stop_timers();
        let process = child.process.take();
        drop(state);
        if let Some(process) = process {
            let _ = process.kill();
        }
        self.notify(name).await;
    }

    /// False when the generation does not run.
    pub async fn terminate_generation(&self, name: &str, generation: u64) -> Result<bool, String> {
        let process = {
            let state = self.0.state.lock().await;
            let child = state.children.get(name);
            child.and_then(|child| child.running(generation).cloned())
        };
        process.map_or(Ok(false), |process| process.kill().map(|()| true))
    }

    pub async fn shutdown(&self) {
        self.whole(|s| async move {
            let names: Vec<String> = {
                let mut state = s.0.state.lock().await;
                if std::mem::replace(&mut state.shutdown, true) {
                    return;
                }
                state.children.keys().cloned().collect()
            };
            for name in names {
                s.end(&name).await;
            }
        })
        .await;
    }

    /// False for a connection of a generation that does not run. A child that nobody supervises may connect.
    pub async fn note_connected(&self, name: &str, generation: u64) -> bool {
        let name = name.to_string();
        self.whole(|s| async move {
            let mut state = s.0.state.lock().await;
            let Some(child) = state.children.get_mut(&name) else {
                return true;
            };
            if child.running(generation).is_none() {
                return false;
            }
            s.connect(&name, child);
            drop(state);
            s.notify(&name).await;
            true
        })
        .await
    }

    fn connect(&self, name: &str, child: &mut Child) {
        child.phase = Phase::Connected;
        child.connected_at = Some(self.0.options.clock.now());
        child.next_restart_at = None;
        child.disconnect_timer = None;
        let (name, generation) = (name.to_string(), child.generation);
        let stable = self.after(TIMER_STABLE, STABLE_CONNECTION, move |s| async move {
            s.mark_stable(&name, generation).await;
        });
        child.stability_timer = Some(stable);
    }

    pub async fn note_disconnected(&self, name: &str, generation: u64) {
        let name = name.to_string();
        self.whole(|s| async move {
            let mut state = s.0.state.lock().await;
            let child = state.children.get_mut(&name);
            let Some(child) = child.filter(|child| child.running(generation).is_some()) else {
                return;
            };
            child.phase = Phase::Starting;
            child.connected_at = None;
            child.stability_timer = None;
            child.disconnect_timer =
                Some(s.overdue_after(TIMER_DISCONNECT_GRACE, DISCONNECT_GRACE, &name, generation));
            drop(state);
            s.notify(&name).await;
        })
        .await;
    }

    pub async fn snapshot(&self, name: &str) -> Option<Snapshot> {
        let state = self.0.state.lock().await;
        state.children.get(name).map(Child::snapshot)
    }

    fn after<F: Future<Output = ()> + Send + 'static>(
        &self,
        timer: &str,
        delay: Duration,
        work: impl FnOnce(Supervisor) -> F + Send + 'static,
    ) -> FuncTimer {
        let options = &self.0.options;
        let supervisor = self.clone();
        let work = move || -> BoxFuture<()> { Box::pin(work(supervisor)) };
        let life = &self.0.life;
        life.after_func(&options.clock, timer, delay, work)
    }

    fn overdue_after(
        &self,
        timer: &'static str,
        limit: Duration,
        name: &str,
        generation: u64,
    ) -> FuncTimer {
        let name = name.to_string();
        self.after(timer, limit, move |s| async move {
            s.connection_overdue(&name, generation, limit).await;
        })
    }

    async fn spawn(&self, name: &str, child: &mut Child) -> Result<(), String> {
        child.generation += 1;
        child.phase = Phase::Starting;
        child.next_restart_at = None;
        child.parked_at = None;
        child.restart_timer = None;
        let generation = child.generation;
        let started = self.start_child(name, child).await;
        let process = match started {
            Ok(process) => process,
            Err(err) => {
                child.last_exit = Some(Exit {
                    at: Some(self.0.options.clock.now()),
                    error: err.clone(),
                    ..Exit::default()
                });
                self.schedule_restart(name, child);
                return Err(err);
            }
        };
        child.exited = Some(self.watch(name, generation, &process));
        child.process = Some(process);
        child.overdue = None;
        child.started_at = Some(self.0.options.clock.now());
        child.disconnect_timer = None;
        if self.0.options.connected_on_start {
            self.connect(name, child);
        } else {
            child.disconnect_timer =
                Some(self.overdue_after(TIMER_START_DEADLINE, START_DEADLINE, name, generation));
        }
        Ok(())
    }

    /// Takes in the end of the process, which waits for the lock that the caller holds.
    fn watch(
        &self,
        name: &str,
        generation: u64,
        process: &Arc<dyn Process>,
    ) -> watch::Receiver<()> {
        let (ended, exited) = watch::channel(());
        let (supervisor, name, wait) = (self.clone(), name.to_string(), process.wait());
        self.0.life.go("supervise-wait", async move {
            let exit = wait.await;
            supervisor.process_exited(&name, generation, exit).await;
            drop(ended);
        });
        exited
    }

    async fn start_child(&self, name: &str, child: &Child) -> Result<Arc<dyn Process>, String> {
        let Some(start) = &child.start else {
            let name = golang::quote(name);
            return Err(format!("supervise: child {name} needs a start function"));
        };
        let generation = child.generation;
        start(StartRequest {
            name: name.into(),
            generation,
            log: self.open_log(name, generation).await,
        })
        .await
    }

    async fn open_log(&self, name: &str, generation: u64) -> Option<File> {
        let dir = self.0.options.log_dir.clone()?;
        let now = golang::rfc3339_local(self.0.options.clock.now());
        let path = filepath::join(&[&dir, &format!("{name}.log")]);
        let line = format!("\n=== {now} starting {name} generation {generation} ===\n");
        let opened = files::run(move |fs| {
            filepath::mkdir_all(fs, &dir, 0o700)
                .map_err(|err| format!("supervise: log dir {dir}: {err}"))?;
            let mut how = OpenOptions::new();
            how.create(true).append(true).mode(0o600);
            let mut file = fs.open(&how, &path).map_err(|err| {
                let err = PathError::new("open", &path, err);
                format!("supervise: log file {path}: {err}")
            })?;
            let _ = file.write_all(line.as_bytes());
            Ok(file)
        })
        .await;
        opened
            .map_err(|err: String| (self.0.options.logf)(err))
            .ok()
    }

    async fn process_exited(&self, name: &str, generation: u64, exit: Exit) {
        let mut state = self.0.state.lock().await;
        let shutdown = state.shutdown;
        let Some(child) = state.children.get_mut(name) else {
            return;
        };
        if generation != child.generation || child.process.is_none() {
            return;
        }
        child.process = None;
        child.connected_at = None;
        child.disconnect_timer = None;
        child.stability_timer = None;
        child.last_exit = Some(Exit {
            at: Some(self.0.options.clock.now()),
            error: child.overdue.clone().unwrap_or(exit.error),
            ..exit
        });
        if child.desired == DesiredState::Running && !shutdown {
            self.schedule_restart(name, child);
        } else {
            child.phase = Phase::Stopped;
            child.next_restart_at = None;
        }
        let snapshot = child.snapshot();
        drop(state);
        self.report(name.into(), snapshot).await;
    }

    fn schedule_restart(&self, name: &str, child: &mut Child) {
        let options = &self.0.options;
        child.restart_timer = None;
        let (quoted, exit) = (golang::quote(name), child.last_exit_detail());
        if child.restart_attempt >= GIVE_UP_AFTER {
            child.phase = Phase::Parked;
            child.next_restart_at = None;
            child.parked_at = Some(options.clock.now());
            (options.logf)(format!(
                "supervise: giving up on {quoted} after {} restarts with no stable connection; last exit: {exit}",
                child.restart_attempt
            ));
            return;
        }
        let delay = RESTART_BACKOFF[child.restart_attempt.min(RESTART_BACKOFF.len() - 1)];
        child.restart_attempt += 1;
        let generation = child.generation;
        (options.logf)(format!(
            "supervise: {quoted} generation {generation} ended: {exit}; restarting in {}",
            golang::duration_string(delay)
        ));
        child.phase = Phase::Backoff;
        child.next_restart_at = Some(options.clock.now() + delay);
        let name = name.to_string();
        let restart = self.after(TIMER_RESTART, delay, move |s| async move {
            s.start_again(name, generation).await;
        });
        child.restart_timer = Some(restart);
    }

    async fn start_again(&self, name: String, generation: u64) {
        let mut state = self.0.state.lock().await;
        let shutdown = state.shutdown;
        let Some(child) = state.children.get_mut(&name) else {
            return;
        };
        if generation != child.generation || child.desired != DesiredState::Running || shutdown {
            return;
        }
        let _ = self.spawn(&name, child).await;
        let snapshot = child.snapshot();
        drop(state);
        self.report(name, snapshot).await;
    }

    async fn mark_stable(&self, name: &str, generation: u64) {
        let mut state = self.0.state.lock().await;
        let Some(child) = state.children.get_mut(name) else {
            return;
        };
        if generation != child.generation || child.phase != Phase::Connected {
            return;
        }
        child.restart_attempt = 0;
        child.stability_timer = None;
        drop(state);
        self.notify(name).await;
    }

    async fn connection_overdue(&self, name: &str, generation: u64, waited: Duration) {
        let waited = golang::duration_string(waited);
        let mut state = self.0.state.lock().await;
        let Some(child) = state.children.get_mut(name) else {
            return;
        };
        if child.phase == Phase::Connected {
            return;
        }
        let Some(process) = child.running(generation).cloned() else {
            return;
        };
        child.disconnect_timer = None;
        child.overdue = Some(format!("stopped after {waited} without a connection"));
        drop(state);
        (self.0.options.logf)(format!(
            "supervise: {} generation {generation} went {waited} without a connection; stopping it",
            golang::quote(name)
        ));
        let _ = process.kill();
    }

    async fn report(&self, name: String, snapshot: Snapshot) {
        if snapshot.phase == Phase::Parked
            && let Some(on_give_up) = &self.0.options.on_give_up
        {
            on_give_up(name.clone(), snapshot).await;
        }
        self.notify(&name).await;
    }

    async fn notify(&self, name: &str) {
        self.0.changed.notify_waiters();
        if let Some(on_change) = &self.0.options.on_change {
            on_change(name.into()).await;
        }
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("supervise: child name is required".into());
    }
    if name == "." || name == ".." || name.contains('/') {
        let name = golang::quote(name);
        return Err(format!(
            "supervise: child name {name} must be a plain file name"
        ));
    }
    Ok(())
}
