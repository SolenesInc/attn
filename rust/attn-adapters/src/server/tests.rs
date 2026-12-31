#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{Exited, TerminalView};
use attn_protocol::ProfileID;
use attn_rt::files::Fs;
use attn_rt::{CancelCtx, CtxError, process};
use parking_lot::Mutex;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout};
use tokio::sync::{Notify, Semaphore, mpsc};

use super::*;
use crate::testhost::TestHost;

/// Passed only when what a test waits for never comes.
const HANG_GUARD: Duration = Duration::from_mins(1);

/// Longer than a failed start takes, and short enough to wait for.
const COOLDOWN: Duration = Duration::from_millis(300);

async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    match tokio::time::timeout(HANG_GUARD, wait).await {
        Ok(got) => got,
        Err(_) => panic!("{what} did not happen"),
    }
}

/// Stops who comes by until the test lets them go on.
struct Gate {
    shut: AtomicBool,
    reached: Semaphore,
    opened: Semaphore,
}

impl Default for Gate {
    fn default() -> Gate {
        Gate {
            shut: AtomicBool::new(false),
            reached: Semaphore::new(0),
            opened: Semaphore::new(0),
        }
    }
}

impl Gate {
    async fn pass(&self) {
        if self.shut.swap(false, SeqCst) {
            self.reached.add_permits(1);
            self.opened.acquire().await.unwrap().forget();
        }
    }

    async fn reached(&self) {
        soon("the gate", self.reached.acquire())
            .await
            .unwrap()
            .forget();
    }

    fn open(&self) {
        self.opened.add_permits(1);
    }
}

struct Harness {
    host: Arc<TestHost>,
    supervisor: Supervisor<String>,
    desired: Mutex<Option<Spec>>,
    quiet: AtomicBool,
    needed: AtomicBool,
    refusal: Mutex<Option<String>>,
    preparing: Gate,
    swapping: Gate,
    swaps: AtomicUsize,
    unsafe_swaps: AtomicUsize,
    swapped: mpsc::UnboundedSender<(Spec, bool)>,
    settled: mpsc::UnboundedSender<RestartState>,
    idle: mpsc::UnboundedSender<String>,
    after_exit: mpsc::UnboundedSender<bool>,
}

struct Seen {
    swapped: mpsc::UnboundedReceiver<(Spec, bool)>,
    settled: mpsc::UnboundedReceiver<RestartState>,
    idle: mpsc::UnboundedReceiver<String>,
    after_exit: mpsc::UnboundedReceiver<bool>,
}

impl Server for Harness {
    type State = String;
    type Prepared = ();

    fn supervisor(&self) -> &Supervisor<String> {
        &self.supervisor
    }

    fn state(&self, profile: &str, _terminal: &str) -> String {
        format!("state of {profile}")
    }

    async fn desired(&self, _profile: &str) -> Option<Spec> {
        self.desired.lock().clone()
    }

    async fn is_quiet(&self, _server: &Arc<Instance<String>>) -> bool {
        self.quiet.load(SeqCst)
    }

    async fn is_needed(&self, _server: &Arc<Instance<String>>) -> bool {
        self.needed.load(SeqCst)
    }

    async fn prepare_swap(
        self: &Arc<Self>,
        _server: &Arc<Instance<String>>,
        _desired: &Spec,
        _now: bool,
    ) -> Result<(), Error> {
        self.preparing.pass().await;
        Ok(())
    }

    async fn swap(
        self: &Arc<Self>,
        server: &Arc<Instance<String>>,
        desired: &Spec,
        now: bool,
        (): (),
    ) -> Swapped {
        self.swapping.pass().await;
        self.swaps.fetch_add(1, SeqCst);
        if !now && server.has_leases() {
            self.unsafe_swaps.fetch_add(1, SeqCst);
        }
        if let Some(refusal) = self.refusal.lock().clone() {
            return Swapped {
                after: None,
                refused: Some(refusal.into()),
            };
        }
        let life = self.host.life.ctx();
        server.advance(life, CtxError::Cause("replaced".into()), desired.clone());
        server.clear_requested();
        self.swapped.send((desired.clone(), now)).unwrap();
        Swapped::default()
    }

    async fn stop_idle(
        self: &Arc<Self>,
        _ctx: &CancelCtx,
        server: &Arc<Instance<String>>,
    ) -> Result<(), Error> {
        self.host.terminals.drop_terminal(server.terminal.as_str());
        server.clear(CtxError::Canceled);
        self.idle.send(server.profile.clone()).unwrap();
        Ok(())
    }

    async fn on_exit(
        self: &Arc<Self>,
        _ctx: &CancelCtx,
        server: &Arc<Instance<String>>,
    ) -> Option<After> {
        server.clear(CtxError::Cause("exited".into()));
        let (harness, server) = (self.clone(), server.clone());
        Some(Box::pin(async move {
            let free = server.ensuring.try_lock().is_ok();
            harness.after_exit.send(free).unwrap();
            let views = [attn_harness::harness::TerminalID::new("view-1")];
            reload_terminals(&*harness.host, "test-server", &views, "server exited").await;
        }))
    }

    async fn state_changed(self: &Arc<Self>, profile: &str) {
        if let Some(server) = self.supervisor.get(profile) {
            let restart = server.restart();
            if !restart.swapping {
                self.settled.send(restart).unwrap();
            }
        }
    }
}

fn harness() -> (Arc<Harness>, Seen) {
    let host = TestHost::new();
    let (swapped, swapped_seen) = mpsc::unbounded_channel();
    let (settled, settled_seen) = mpsc::unbounded_channel();
    let (idle, idle_seen) = mpsc::unbounded_channel();
    let (after_exit, after_exit_seen) = mpsc::unbounded_channel();
    let harness = Harness {
        supervisor: Supervisor::new(Config {
            name: "test-server",
            terminal_prefix: "test-server-",
            host: host.clone(),
            stop_grace: Duration::from_secs(20),
            start_timeout: HANG_GUARD,
            start_cooldown: COOLDOWN,
            idle_pause_point: None,
            exit_pause_point: None,
        }),
        host,
        desired: Mutex::new(Some(version("2.0.0"))),
        quiet: AtomicBool::new(true),
        needed: AtomicBool::new(true),
        refusal: Mutex::default(),
        preparing: Gate::default(),
        swapping: Gate::default(),
        swaps: AtomicUsize::new(0),
        unsafe_swaps: AtomicUsize::new(0),
        swapped,
        settled,
        idle,
        after_exit,
    };
    let seen = Seen {
        swapped: swapped_seen,
        settled: settled_seen,
        idle: idle_seen,
        after_exit: after_exit_seen,
    };
    (Arc::new(harness), seen)
}

fn version(version: &str) -> Spec {
    Spec {
        version: version.into(),
        ..Spec::default()
    }
}

fn connected(harness: &Arc<Harness>) -> Arc<Instance<String>> {
    let server = instance(&**harness, "p1");
    server.connect(CtxError::Canceled, version("1.0.0"));
    server
}

/// Ends the daemon and waits for its tasks.
async fn drained(harness: &Harness) {
    harness.host.life.end();
    soon("the end of every task", harness.host.life.wait(|_| {})).await;
}

#[tokio::test]
async fn a_drifted_server_is_replaced_once_its_last_lease_ends_and_nobody_would_notice() {
    let (h, mut seen) = harness();
    let server = instance(&*h, "p1");
    assert_eq!(server.state, "state of p1");
    assert!(h.supervisor.runs_terminal(server.terminal.as_str()));
    assert!(Arc::ptr_eq(
        &h.supervisor.by_terminal(server.terminal.as_str()).unwrap(),
        &server
    ));
    let life = h.host.life.ctx();
    let (first, following) = server.advance(life, CtxError::Canceled, version("1.0.0"));
    assert!(server.is_generation(first) && following.err().is_none());

    let lease = acquire_lease(&h, "p1").await;
    assert!(drift_pending(&*h, "p1").await);
    reconcile_when_quiet(&h, "p1").await;
    assert_eq!(h.swaps.load(SeqCst), 0);

    drop(lease);
    let (to, now) = soon("the swap", seen.swapped.recv()).await.unwrap();
    assert_eq!((to, now), (version("2.0.0"), false));
    assert!(!server.is_generation(first));
    assert_eq!(following.err(), Some(CtxError::Cause("replaced".into())));
    assert!(!drift_pending(&*h, "p1").await);

    h.quiet.store(false, SeqCst);
    *h.desired.lock() = Some(version("3.0.0"));
    reconcile_when_quiet(&h, "p1").await;
    assert_eq!(h.swaps.load(SeqCst), 1);
    h.quiet.store(true, SeqCst);
    soon("the settling", seen.settled.recv()).await;
    reconcile_all_when_quiet(&h).await;
    let (to, _) = soon("the second swap", seen.swapped.recv()).await.unwrap();
    assert_eq!(to, version("3.0.0"));
    drained(&h).await;
}

#[tokio::test]
async fn a_refused_restart_waits_until_it_is_asked_for_or_something_else_is_desired() {
    let (h, mut seen) = harness();
    let server = connected(&h);
    *h.refusal.lock() = Some("line 1\nbad config".into());
    reconcile_when_quiet(&h, "p1").await;
    let restart = soon("the refusal", seen.settled.recv()).await.unwrap();
    assert_eq!(restart.refusal, "bad config");
    assert!(!drift_pending(&*h, "p1").await);
    reconcile_when_quiet(&h, "p1").await;
    assert_eq!(h.swaps.load(SeqCst), 1);

    assert!(request_restart(&h, "p1", false).await);
    loop {
        let restart = soon("the second refusal", seen.settled.recv())
            .await
            .unwrap();
        if restart.refusal == "bad config" {
            break;
        }
    }
    assert_eq!(h.swaps.load(SeqCst), 2);
    assert!(!server.restart().requested);
    *h.desired.lock() = Some(version("2.0.1"));
    assert!(drift_pending(&*h, "p1").await);
    assert!(!request_restart(&h, "p2", true).await);
    drained(&h).await;
}

#[tokio::test]
async fn a_lease_taken_while_a_swap_prepares_puts_the_swap_off() {
    let (h, mut seen) = harness();
    connected(&h);
    h.preparing.shut.store(true, SeqCst);
    reconcile_when_quiet(&h, "p1").await;
    h.preparing.reached().await;
    let lease = acquire_lease(&h, "p1").await;
    h.preparing.open();
    soon("the settling", seen.settled.recv()).await;
    assert_eq!(h.swaps.load(SeqCst), 0);

    drop(lease);
    let (to, _) = soon("the swap", seen.swapped.recv()).await.unwrap();
    assert_eq!(to, version("2.0.0"));
    drained(&h).await;
}

#[tokio::test]
async fn a_swap_that_became_noticeable_while_it_prepared_happens_later() {
    let (h, mut seen) = harness();
    connected(&h);
    h.preparing.shut.store(true, SeqCst);
    reconcile_when_quiet(&h, "p1").await;
    h.preparing.reached().await;
    h.quiet.store(false, SeqCst);
    h.preparing.open();
    soon("the settling", seen.settled.recv()).await;
    assert_eq!(h.swaps.load(SeqCst), 0);

    h.quiet.store(true, SeqCst);
    reconcile_when_quiet(&h, "p1").await;
    soon("the swap", seen.swapped.recv()).await;
    drained(&h).await;
}

#[tokio::test]
async fn a_lease_waits_while_the_server_is_replaced() {
    let (h, _seen) = harness();
    connected(&h);
    h.swapping.shut.store(true, SeqCst);
    reconcile_when_quiet(&h, "p1").await;
    h.swapping.reached().await;
    let mut waiting = Box::pin(acquire_lease(&h, "p1"));
    assert!(futures_util::poll!(&mut waiting).is_pending());
    h.swapping.open();
    drop(soon("the lease", waiting).await);
    assert_eq!(h.unsafe_swaps.load(SeqCst), 0);
    drained(&h).await;
}

#[tokio::test]
async fn a_restart_that_does_not_wait_follows_the_swap_under_way() {
    let (h, mut seen) = harness();
    let server = connected(&h);
    h.swapping.shut.store(true, SeqCst);
    reconcile_when_quiet(&h, "p1").await;
    h.swapping.reached().await;
    let _lease_waits = Box::pin(acquire_lease(&h, "p1"));
    assert!(request_restart(&h, "p1", true).await);
    h.swapping.open();
    assert!(!soon("the first swap", seen.swapped.recv()).await.unwrap().1);
    assert!(
        soon("the forced swap", seen.swapped.recv())
            .await
            .unwrap()
            .1
    );
    let restart = soon("the settling", seen.settled.recv()).await.unwrap();
    assert!(!restart.swapping && restart.force_at.is_none());
    assert!(!server.restart().requested);
    drained(&h).await;
}

#[tokio::test]
async fn a_daemon_that_stops_leaves_no_swap_marked() {
    let (h, _seen) = harness();
    let server = connected(&h);
    h.host.life.end();
    reconcile_when_quiet(&h, "p1").await;
    assert!(request_restart(&h, "p1", true).await);
    assert!(!server.restart().swapping);
    assert_eq!(h.swaps.load(SeqCst), 0);
}

#[tokio::test]
async fn a_restart_goes_on_when_who_asked_for_it_stops_waiting() {
    let (h, mut seen) = harness();
    connected(&h);
    let mut asking = Box::pin(request_restart(&h, "p1", true));
    assert!(futures_util::poll!(&mut asking).is_pending());
    drop(asking);
    assert!(soon("the swap", seen.swapped.recv()).await.unwrap().1);
    drained(&h).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leases_and_restarts_at_once_never_replace_a_server_in_use() {
    let (h, mut seen) = harness();
    connected(&h);
    let versions = Arc::new(AtomicUsize::new(3));
    let leasing = (0..8).map(|_| {
        let h = h.clone();
        tokio::spawn(async move {
            for _ in 0..40 {
                let lease = acquire_lease(&h, "p1").await;
                drift_pending(&*h, "p1").await;
                tokio::task::yield_now().await;
                drop(lease);
            }
        })
    });
    let restarting = (0..4).map(|_| {
        let (h, versions) = (h.clone(), versions.clone());
        tokio::spawn(async move {
            for _ in 0..30 {
                let next = versions.fetch_add(1, SeqCst);
                *h.desired.lock() = Some(version(&next.to_string()));
                reconcile_when_quiet(&h, "p1").await;
                request_restart(&h, "p1", false).await;
            }
        })
    });
    for task in leasing.chain(restarting).collect::<Vec<_>>() {
        soon("every lease and restart", task).await.unwrap();
    }
    request_restart(&h, "p1", true).await;
    soon("a swap", seen.swapped.recv()).await.unwrap();
    drained(&h).await;
    assert_eq!(h.unsafe_swaps.load(SeqCst), 0);
}

/// Starts a server that answers at the given probe, or never.
struct Starts {
    host: Arc<TestHost>,
    server: Arc<Instance<String>>,
    runs: bool,
    answers_at: usize,
    probes: usize,
    starts: Arc<AtomicUsize>,
}

impl Waited for Starts {
    async fn probe(&mut self) -> Probe {
        self.probes += 1;
        if self.probes < self.answers_at {
            return Probe::Waiting(Some("connection refused".into()));
        }
        self.server.connect(CtxError::Canceled, version("1.0"));
        Probe::Ready
    }

    async fn exited(&mut self, last: Option<Error>) -> Error {
        format!("it exited: {}", last.unwrap()).into()
    }

    async fn timed_out(&mut self, _last: Option<Error>) -> Error {
        "it did not answer".into()
    }
}

impl EnsureOps<Harness> for Starts {
    fn already_connected(&mut self) -> bool {
        self.server.connected()
    }

    async fn adopt(&mut self, _ctx: &CancelCtx, running: bool) -> Result<Adopted, Error> {
        Ok(match running {
            true => Adopted::NeedsProbe,
            false => Adopted::Restart,
        })
    }

    async fn start(&mut self, _ctx: &CancelCtx) -> Result<(), Error> {
        self.starts.fetch_add(1, SeqCst);
        self.host
            .terminals
            .put(self.server.terminal.as_str(), self.runs, 0);
        Ok(())
    }

    fn cooling_down(&mut self, _elapsed: Duration, failure: String) -> Error {
        format!("cooling down: {failure}").into()
    }
}

#[tokio::test]
async fn a_server_is_started_once_kept_while_leased_and_stopped_when_idle() {
    let (h, mut seen) = harness();
    h.quiet.store(false, SeqCst);
    let ctx = h.host.life.ctx().clone();
    let starts = Arc::new(AtomicUsize::new(0));
    let ops = |runs, answers_at| {
        let (host, starts) = (h.host.clone(), starts.clone());
        move |server| Starts {
            host,
            server,
            runs,
            answers_at,
            probes: 0,
            starts,
        }
    };
    let failed = ensure(&h, &ctx, "p1", true, ops(false, 9)).await.err();
    assert_eq!(failed.unwrap().to_string(), "it exited: connection refused");
    let cooling = ensure(&h, &ctx, "p1", true, ops(true, 1)).await.err();
    let told = "cooling down: it exited: connection refused";
    assert_eq!(cooling.unwrap().to_string(), told);
    assert_eq!(starts.load(SeqCst), 1);

    let server = instance(&*h, "p1");
    assert!(!server.has_leases());
    tokio::time::sleep(COOLDOWN).await;
    let (one, other) = tokio::join!(
        ensure(&h, &ctx, "p1", true, ops(true, 2)),
        ensure(&h, &ctx, "p1", true, ops(true, 2)),
    );
    let (one, other) = (one.ok().unwrap(), other.ok().unwrap());
    assert_eq!(starts.load(SeqCst), 2);

    h.needed.store(false, SeqCst);
    release_if_idle(&h, "p1").await;
    drop(one.lease);
    release_if_idle(&h, "p1").await;
    assert!(seen.idle.try_recv().is_err());
    drop(other.lease);
    assert_eq!(soon("the idle stop", seen.idle.recv()).await.unwrap(), "p1");
    drained(&h).await;
}

#[tokio::test]
async fn an_exited_server_is_removed_before_its_views_start_again() {
    let (h, mut seen) = harness();
    let server = connected(&h);
    h.host.terminals.put("view-1", true, 0);
    let showing = (
        attn_harness::harness::TerminalID::new("view-1"),
        attn_harness::harness::SessionID::new("s-1"),
    );
    h.host.sessions.showing.lock().extend([showing]);
    *h.host.sessions.reload_fails.lock() = Some("no".into());
    let exit = server.exit_signal();

    h.host.terminals.put(server.terminal.as_str(), true, 0);
    terminal_exited(&h, server.terminal.as_str(), Exited::default()).await;
    assert!(exit.is_cancelled() && server.connected());

    h.host.terminals.drop_terminal(server.terminal.as_str());
    terminal_exited(&h, server.terminal.as_str(), Exited::default()).await;
    assert!(seen.after_exit.try_recv().unwrap());
    assert!(!server.connected());
    let removed = format!("remove exited {}", server.terminal);
    assert_eq!(h.host.terminals.asked(), [removed]);
    assert_eq!(*h.host.sessions.reloaded.lock(), ["s-1 100x40"]);
    let told = "s-1: server exited and attn could not relaunch this terminal: no";
    assert_eq!(*h.host.sessions.unconfirmed.lock(), [told]);
    let logged = "test-server: relaunch terminal view-1 (server exited): no";
    assert_eq!(h.host.log(), [logged]);
}

fn sleeper(ignores: bool) -> process::Command {
    let mut command = process::command("/bin/sh");
    let script = match ignores {
        true => "trap '' TERM; echo ready >&2; while :; do sleep 60; done",
        false => "echo ready >&2; exec sleep 60",
    };
    command.args(["-c", script]).stderr(Stdio::piped());
    command
}

/// Answers once it wrote a line.
struct Sleeper {
    errors: TailBuffer,
    answers: bool,
    runs: Arc<Notify>,
    pid: Option<u32>,
    ended: Vec<String>,
}

impl Sleeper {
    fn new(answers: bool) -> Sleeper {
        Sleeper {
            errors: TailBuffer::new(0),
            answers,
            runs: Arc::default(),
            pid: None,
            ended: Vec::new(),
        }
    }

    async fn run(&mut self, h: &TestHost, ignores: bool, start: Duration) -> Result<(), Error> {
        let times = SubprocessTimes {
            start,
            stop: Some(match ignores {
                true => Duration::from_millis(50),
                false => HANG_GUARD,
            }),
        };
        let errors = self.errors.clone();
        let (ctx, command) = (h.life.ctx().clone(), sleeper(ignores));
        run_subprocess(&ctx, h, "testSubprocess", command, &errors, times, self).await
    }

    fn gone(&self) -> bool {
        let pid = i32::try_from(self.pid.unwrap()).unwrap();
        // SAFETY: signal 0 only asks whether the process is there.
        unsafe { libc::kill(pid, 0) != 0 }
    }
}

impl Subprocess for Sleeper {
    fn started(&mut self, process: &mut Child) {
        self.pid = process.id();
        self.runs.notify_one();
    }

    async fn poll(&mut self, _ctx: &CancelCtx) -> Result<(), Option<Error>> {
        match self.answers && self.errors.text().ends_with('\n') {
            true => Ok(()),
            false => Err(None),
        }
    }

    fn exited(&mut self, waited: &str) -> Error {
        format!("it exited: {waited}").into()
    }

    fn timed_out(&mut self, last: Error) -> Error {
        format!("it did not answer: {last}").into()
    }

    fn stop_failed(&mut self, waited: &str) -> Result<(), Error> {
        self.ended.push(waited.into());
        Ok(())
    }

    fn stop_timed_out(&mut self, _late: Option<CtxError>) -> Result<(), Error> {
        Err("it did not end".into())
    }
}

#[tokio::test]
async fn a_program_runs_until_it_answered_and_is_never_left_running() {
    let h = TestHost::new();
    let mut ends = Sleeper::new(true);
    ends.run(&h, false, HANG_GUARD).await.unwrap();
    assert_eq!(ends.ended, ["signal: terminated"]);
    assert!(ends.gone());

    let mut ignores = Sleeper::new(true);
    let failed = ignores.run(&h, true, HANG_GUARD).await.unwrap_err();
    assert_eq!(failed.to_string(), "it did not end");
    assert!(ignores.gone());

    let mut silent = Sleeper::new(false);
    let failed = silent.run(&h, false, Duration::from_millis(50)).await;
    let told = "it did not answer: context deadline exceeded";
    assert_eq!(failed.unwrap_err().to_string(), told);
    assert!(silent.gone());

    let mut dropped = Sleeper::new(false);
    let runs = dropped.runs.clone();
    tokio::select! {
        biased;
        ended = dropped.run(&h, false, HANG_GUARD) => panic!("it ended: {ended:?}"),
        () = soon("the start of the process", runs.notified()) => {}
    }
    h.life.end();
    soon("the end of the process", h.life.wait(|_| {})).await;
    assert!(dropped.gone());

    let mut late = Sleeper::new(true);
    let refused = late.run(&h, false, HANG_GUARD).await.unwrap_err();
    assert!(refused.is::<Stopping>());
}

/// Leaves a program behind that holds its output and its errors.
struct Wrapper {
    errors: TailBuffer,
    output: Option<ChildStdout>,
}

impl Subprocess for Wrapper {
    fn started(&mut self, process: &mut Child) {
        self.output = process.stdout.take();
    }

    async fn poll(&mut self, _ctx: &CancelCtx) -> Result<(), Option<Error>> {
        match self.errors.text().is_empty() {
            true => Err(None),
            false => Ok(()),
        }
    }

    fn exited(&mut self, waited: &str) -> Error {
        waited.into()
    }

    fn timed_out(&mut self, last: Error) -> Error {
        last
    }
}

#[tokio::test]
async fn what_a_program_leaves_behind_is_killed_with_it() {
    let h = TestHost::new();
    let mut command = process::command("/bin/sh");
    command
        .args(["-c", "sleep 60 & echo ready >&2; wait"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut wrapper = Wrapper {
        errors: TailBuffer::new(0),
        output: None,
    };
    let errors = wrapper.errors.clone();
    let times = SubprocessTimes {
        start: HANG_GUARD,
        stop: Some(Duration::from_millis(50)),
    };
    let ctx = CancelCtx::background();
    let ran = run_subprocess(&ctx, &*h, "test", command, &errors, times, &mut wrapper);
    soon("the end of the program", ran).await.unwrap();
    let mut output = wrapper.output.unwrap();
    let mut rest = Vec::new();
    let ended = output.read_to_end(&mut rest);
    soon("the end of what it left behind", ended).await.unwrap();
}

#[tokio::test]
async fn a_server_that_ignores_its_signal_is_killed_after_the_grace() {
    let (h, _seen) = harness();
    let server = connected(&h);
    let mut command = sleeper(true);
    command.kill_on_drop(true);
    let mut child = process::spawn(HANG_GUARD, command).await.unwrap();
    let pid = i32::try_from(child.id().unwrap()).unwrap();
    h.host.terminals.put(server.terminal.as_str(), true, pid);
    stop_process(&*h, &server, Duration::from_millis(1)).await;
    let killed = format!("kill {} 9", server.terminal);
    assert_eq!(h.host.terminals.asked(), [killed]);
    let logged = "test-server: the server of profile p1 still ran 1ms after SIGTERM; killing it";
    assert_eq!(h.host.log(), [logged]);
    child.start_kill().unwrap();
    child.wait().await.unwrap();

    stop_process(&*h, &server, Duration::ZERO).await;
    assert_eq!(h.host.log().len(), 1);
}

struct Processes(Mutex<Vec<String>>);

impl ServerProcesses for Processes {
    fn terminal(&self, profile: &str) -> attn_harness::harness::TerminalID {
        terminal_id("test-", profile)
    }

    async fn launched(&self, session: &str) -> bool {
        session == "mine"
    }

    async fn reconnect(&self, _ctx: &CancelCtx, profile: &str) -> Result<(), Error> {
        self.0.lock().push(format!("reconnect {profile}"));
        Err("refused".into())
    }

    async fn missing(&self, profile: &str) {
        self.0.lock().push(format!("missing {profile}"));
    }
}

#[tokio::test]
async fn servers_and_views_of_an_earlier_daemon_are_taken_up_or_removed() {
    let host = TestHost::new();
    *host.profiles.lock() = vec!["a".into(), "b".into()];
    let session = |id: &str, profile: &str| attn_protocol::Session {
        id: attn_harness::harness::SessionID::new(id),
        profile_id: ProfileID::new(profile),
        ..attn_protocol::Session::default()
    };
    *host.sessions.all.lock() = vec![session("mine", "gone"), session("other", "else")];
    let server_terminal = terminal_id("test-", "a");
    for terminal in [server_terminal.as_str(), "stray", "not-ours"] {
        host.terminals.put(terminal, true, 0);
    }
    host.terminals
        .not_owned
        .lock()
        .insert(attn_harness::harness::TerminalID::new("not-ours"));
    let servers = Processes(Mutex::default());
    let ctx = CancelCtx::background();
    recover_processes(&ctx, &*host, "test", &servers).await;
    let did = ["reconnect a", "missing b", "missing gone"];
    assert_eq!(*servers.0.lock(), did);
    assert_eq!(host.terminals.asked(), ["remove stray"]);
    let logged = "test: reconnect to the server of profile a: refused";
    assert_eq!(host.log(), [logged]);

    let view = |terminal: &str, kind: &str| TerminalView {
        terminal: attn_harness::harness::TerminalID::new(terminal),
        kind: kind.into(),
        profile: "a".into(),
    };
    *host.records.views.lock() = vec![
        view("not-ours", "link"),
        view("ended", "link"),
        view("ended-too", "other"),
    ];
    let mut opened = Vec::new();
    recover_views(&ctx, &*host, "test", "link", |view| {
        opened.push(view.terminal);
        async { Ok(()) }
    })
    .await;
    assert_eq!(opened, [attn_harness::harness::TerminalID::new("not-ours")]);
    let left = [view("not-ours", "link"), view("ended-too", "other")];
    assert_eq!(*host.records.views.lock(), left);
}

#[tokio::test]
async fn the_configuration_of_a_server_is_kept_as_its_digest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.config");
    let path = path.to_str().unwrap().to_string();
    attn_rt::files::run(move |fs: &Fs| {
        assert_eq!(read_config_hash(fs, &path).unwrap(), "");
        write_config_hash(fs, &path, "abc\n").unwrap();
        assert_eq!(read_config_hash(fs, &path).unwrap(), "abc");
    })
    .await;
}
