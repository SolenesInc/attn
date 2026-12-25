use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::config;
use attn_foundation::who::Actor;
use attn_protocol::LaunchStep;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{SessionClose, SessionLaunch};
use attn_terminals::ptybackend::Error;

use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use super::steps::{self, Step};
use super::websocket::WsClient;
use super::{Daemon, Features};
use crate::pausepoints;
use crate::sessions::BeginClosing;

// Go's own numbers, unmeasured there too.
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_TIMEOUT: Duration = Duration::from_secs(5);
const STARTUP_RETRIES: usize = 2;
const STARTUP_RETRY_DELAY: Duration = Duration::from_millis(500);
const DEFERRED_RECOVERY_ATTEMPTS: usize = 3;
const DEFERRED_RECOVERY_RETRY_INTERVAL: Duration = Duration::from_secs(10);
const SHARED_HOST_PROBE_TIMEOUT: Duration = Duration::from_secs(20);

const LAUNCH_CUT: &str = "attn restarted while this terminal was starting, and this daemon does not start it again: close it and open another";

/// The sessions that recovery may change, and when it began. What a client opens or changes after that is not its to settle.
pub struct PreviousRun {
    sessions: BTreeSet<String>,
    recovery_began: SystemTime,
}

pub struct Recovery {
    recovering: bool,
    terminals_found: bool,
    pub waiting: Vec<Arc<WsClient>>,
    previous: Option<Arc<PreviousRun>>,
    began: SystemTime,
    settled: CancellationToken,
}

impl Recovery {
    pub fn pending() -> Recovery {
        Recovery {
            recovering: true,
            terminals_found: false,
            waiting: Vec::new(),
            previous: None,
            began: UNIX_EPOCH,
            settled: CancellationToken::new(),
        }
    }

    pub fn holds_back(&mut self, client: &Arc<WsClient>) -> bool {
        if self.recovering {
            self.waiting.push(client.clone());
        }
        self.recovering
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::RememberPreviousRun, |d, _| async move {
        let previous = d.previous_run().await;
        let mut recovery = d.recovery.lock();
        recovery.began = previous.recovery_began;
        recovery.previous = Some(Arc::new(previous));
        drop(recovery);
        Ok(())
    });
    f.step(Step::RecoverTerminals, |d, _| d.recover_terminals());
    f.step(Step::ValidateSharedPtyHost, |d, _| {
        d.validate_shared_pty_host()
    });
    f.step(Step::FinishRecovery, |d, _| d.finish_recovery());
}

impl Daemon {
    pub fn is_recovering(&self) -> bool {
        self.recovery.lock().recovering
    }

    /// Whether attn knows which terminals of the run before it still run. True before the rest of the recovery is over.
    pub fn terminals_found(&self) -> bool {
        self.recovery.lock().terminals_found
    }

    /// When this run began to recover. What started later is its own.
    pub fn recovery_began(&self) -> SystemTime {
        self.recovery.lock().began
    }

    /// Returns once recovery is over, whether or not it was when asked.
    pub fn recovery_settled(&self) -> WaitForCancellationFutureOwned {
        self.recovery.lock().settled.clone().cancelled_owned()
    }

    pub async fn startup_recovery(self: &Arc<Self>, home: Option<CancelCtx>) {
        pausepoint::at(pausepoints::DAEMON_STARTUP_RECOVERY).await;
        let recovered = self.run_steps(steps::RECOVER, home.as_ref()).await;
        if let Err(err) = recovered {
            return self.logf(&format!("startup recovery: {err}"));
        }
        let after = async {
            self.recover_home(home.as_ref()).await?;
            self.run_steps(steps::AFTER_RECOVERY, None).await
        };
        if let Err(err) = after.await {
            self.logf(&format!("startup recovery: {err}"));
        }
    }

    async fn recover_terminals(self: Arc<Self>) -> Result<(), String> {
        let previous = self.recovery.lock().previous.take();
        if let Some(previous) = previous {
            self.recover_sessions(previous).await;
        }
        self.recovery.lock().terminals_found = true;
        pausepoint::at(pausepoints::DAEMON_TERMINALS_FOUND).await;
        Ok(())
    }

    async fn finish_recovery(self: Arc<Self>) -> Result<(), String> {
        let waiting = {
            let mut recovery = self.recovery.lock();
            recovery.recovering = false;
            recovery.settled.cancel();
            std::mem::take(&mut recovery.waiting)
        };
        for client in waiting {
            self.send_initial_state(&client, None).await;
        }
        Ok(())
    }

    async fn validate_shared_pty_host(self: Arc<Self>) -> Result<(), String> {
        let skip = config::trimmed_env("ATTN_PTY_SKIP_STARTUP_PROBE").to_lowercase();
        if ["1", "true", "yes", "on"].contains(&skip.as_str()) {
            return Ok(());
        }
        let d = self.clone();
        self.life
            .go("validateSharedPTYHostAfterRecovery", async move {
                let (ctx, _done) = d.life.ctx().with_timeout(SHARED_HOST_PROBE_TIMEOUT);
                if let Err(err) = d.backend.probe(&ctx).await {
                    d.logf(&format!("shared PTY host candidate validation: {err}"));
                }
            });
        Ok(())
    }

    /// A stop does not cancel it: a cancelled probe would read as a terminal that cannot be recovered.
    async fn recover_pty_backend(&self, limit: Duration) -> bool {
        let (ctx, _done) = CancelCtx::background().with_timeout(limit);
        match self.backend.recover(&ctx).await {
            Ok(report) => {
                self.logf(&format!(
                    "PTY recovery: recovered={} pruned={} missing={} failed={}",
                    report.recovered, report.pruned, report.missing, report.failed
                ));
                report.missing == 0 && report.failed == 0
            }
            Err((_, err)) => {
                self.logf(&format!("PTY recovery failed: {err}"));
                false
            }
        }
    }

    /// What the daemon finds in its store before any client can reach it. A session of another machine is not its to settle.
    async fn previous_run(&self) -> PreviousRun {
        let mut sessions = BTreeSet::new();
        for session in self.store.sessions("").await {
            let copied = self.store.session_host(&session.id).await;
            if session.host.is_none() && !copied.is_some_and(|(_, copied)| copied) {
                sessions.insert(session.id);
            }
        }
        PreviousRun {
            sessions,
            recovery_began: self.clock.wall(),
        }
    }

    async fn recover_sessions(self: &Arc<Self>, previous: Arc<PreviousRun>) {
        let mut complete = self.recover_pty_backend(RECOVERY_TIMEOUT).await;
        for attempt in 1..=STARTUP_RETRIES {
            if complete {
                break;
            }
            if attempt > 1 {
                tokio::time::sleep(STARTUP_RETRY_DELAY).await;
            }
            complete = self.recover_pty_backend(RETRY_TIMEOUT).await;
        }
        let unsettled = self.reconcile_sessions(&previous, complete, complete).await;
        self.stop_terminals_without_session().await;
        if unsettled > 0 {
            self.logf(&format!(
                "recovery: {unsettled} sessions are unsettled; trying again"
            ));
            let d = self.clone();
            self.life.go("runDeferredWorkerReconciliation", async move {
                d.recover_what_was_unreachable(&previous).await
            });
        }
    }

    /// The last attempt settles every session, whether or not the terminal host answered by then.
    async fn recover_what_was_unreachable(self: &Arc<Self>, previous: &PreviousRun) {
        for attempt in 1..=DEFERRED_RECOVERY_ATTEMPTS {
            if attempt > 1 {
                let mut retry = self
                    .clock
                    .new_timer("pty-recovery-retry", DEFERRED_RECOVERY_RETRY_INTERVAL);
                tokio::select! {
                    biased;
                    () = self.life.done().cancelled() => return,
                    _ = retry.fired() => {}
                }
            }
            let complete = self.recover_pty_backend(RETRY_TIMEOUT).await;
            if complete || attempt == DEFERRED_RECOVERY_ATTEMPTS {
                let unsettled = self.reconcile_sessions(previous, complete, true).await;
                if unsettled > 0 {
                    self.logf(&format!("recovery: {unsettled} sessions stay unsettled"));
                }
                return;
            }
        }
    }

    /// Brings the sessions of the previous run in line with the terminals that still run, and answers how many it could
    /// not settle. Clients open, close and revive sessions beside it, so it changes one only under the session's lock.
    async fn reconcile_sessions(
        self: &Arc<Self>,
        previous: &PreviousRun,
        complete: bool,
        settle: bool,
    ) -> usize {
        let ctx = CancelCtx::background();
        let closing = self.store.session_teardown_intent_ids().await;
        let mut live = HashSet::new();
        for terminal in self.backend.terminal_ids() {
            let Some(session) = self.terminals.showing(&terminal) else {
                continue;
            };
            if !closing.contains(&session) {
                self.recover_live_terminal(&ctx, previous, &session, &terminal)
                    .await;
            }
            live.insert(session);
        }
        for session in &closing {
            self.finish_interrupted_close(session, complete).await;
        }
        let mut unsettled = 0;
        for session in &previous.sessions {
            if live.contains(session) || closing.contains(session) {
                continue;
            }
            let terminals = self.terminals.of(session);
            let running = match terminals.first() {
                Some(terminal) => self.backend.session_likely_alive(&ctx, terminal).await,
                None => Ok(false),
            };
            if !self
                .recover_missing_session(previous, session, running, settle)
                .await
            {
                unsettled += 1;
            }
        }
        unsettled
    }

    /// False when a later pass has to look again.
    async fn recover_missing_session(
        &self,
        previous: &PreviousRun,
        id: &str,
        running: Result<bool, Error>,
        settle: bool,
    ) -> bool {
        let _lease = self.lock_session_lifecycle(id).await;
        if self.session_teardown_in_flight(id) || self.sessions.lifecycles().launch_active(id) {
            return true;
        }
        let Some(session) = self.store.session(id).await else {
            return true;
        };
        if session.agent != "shell" {
            return true;
        }
        let updated = attn_rt::golang::parse_rfc3339(&session.state_updated_at);
        if updated.is_some_and(|at| at > previous.recovery_began)
            || self.terminals.started_after(id, previous.recovery_began)
        {
            return false;
        }
        match running {
            Err(err) => {
                self.logf(&format!(
                    "worker liveness probe failed for session {id}: {err}"
                ));
                return false;
            }
            Ok(true) => return true,
            Ok(false) if !settle => return false,
            Ok(false) => {}
        }
        let launch = self.store.session_launch(id).await;
        let settled = session.state == "recoverable" || self.store.session_exit(id).await.is_some();
        match launch.map(unfinished_step) {
            Some(Some((index, step))) => {
                self.fail_launch_step(id, index, step, LAUNCH_CUT).await;
            }
            Some(None) => {}
            None if settled => {}
            None => {
                self.logf(&format!(
                    "recovery: session {id} has no running terminal; it is recoverable"
                ));
                let _monitor = self.monitors.lock_state(id.to_string()).await;
                self.recover_runtime(id, "recoverable", false).await;
            }
        }
        true
    }

    async fn stop_terminals_without_session(self: &Arc<Self>) {
        for terminal in self.backend.terminal_ids() {
            if self.terminals.showing(&terminal).is_none() && !self.terminals.is_ending(&terminal) {
                self.logf(&format!(
                    "recovery stopped terminal {terminal}: no open session shows it"
                ));
                self.remove_retrying(&terminal, "").await;
            }
        }
    }

    /// The caller holds the session's lock in `monitors`.
    pub async fn recover_runtime(&self, session: &str, state: &str, live: bool) {
        match self.save_session_runtime(session, state, live, None).await {
            Ok(true) => {
                if state == "recoverable" {
                    self.mark_session_recoverable(session).await;
                }
                self.announce_committed().await
            }
            Ok(false) => {}
            Err(err) => self.logf(&format!("worker reconciliation: session {session}: {err}")),
        }
    }

    async fn recover_live_terminal(
        &self,
        ctx: &CancelCtx,
        previous: &PreviousRun,
        session: &str,
        terminal: &str,
    ) {
        let info = match self.backend.session_info(ctx, terminal).await {
            Ok(info) => info,
            Err(err) => {
                return self.logf(&format!(
                    "worker reconciliation: terminal {terminal}: {err}"
                ));
            }
        };
        self.terminals.set_title(terminal, info.title);
        if info.running && previous.sessions.contains(session) {
            self.recover_live_session(session).await;
            if let Some(monitor) = self.monitors.of(session) {
                monitor.refresh().await;
            }
        }
        if let Some(seen) = info.last_signal {
            self.handle_pty_state(terminal, &seen).await;
        }
    }

    async fn recover_live_session(&self, id: &str) {
        let _lease = self.lock_session_lifecycle(id).await;
        if self.session_teardown_in_flight(id) || self.sessions.lifecycles().launch_active(id) {
            return;
        }
        let _monitor = self.monitors.lock_state(id.to_string()).await;
        let Some(session) = self.store.session(id).await else {
            return;
        };
        let live = self.store.session_runtime_records(id).await.live;
        if !live && self.store.session_exit(id).await.is_none() {
            self.recover_runtime(id, &session.state, true).await;
        }
        let launch = self.store.session_launch(id).await;
        if launch.and_then(unfinished_step).is_some() {
            self.end_launch(id).await;
        }
    }

    async fn finish_interrupted_close(self: &Arc<Self>, session: &str, complete: bool) {
        if self.session_teardown_in_flight(session) {
            return;
        }
        if self.store.session(session).await.is_some() {
            let closed = SessionClose {
                by: Some(Actor::ATTN),
                ..SessionClose::default()
            };
            return match self.begin_session_close(session, closed, None).await {
                Ok(teardown) => self.finish_session_close(teardown).await,
                Err(err) => self.logf(&format!("finishing the close of session {session}: {err}")),
            };
        }
        let lease = self.lock_session_lifecycle(session).await;
        let closing = self.sessions.lifecycles().begin_closing(session);
        let Ok(BeginClosing::Begun(_closing)) = closing else {
            return;
        };
        drop(lease);
        let now = self.clock.wall();
        let prepared = self
            .store
            .prepare_existing_session_teardown(session, now)
            .await;
        let terminal = match prepared {
            Ok(Some(run)) => run.terminal_id,
            Ok(None) => return,
            Err(err) => {
                return self.logf(&format!(
                    "session teardown recovery failed for {session}: {err}"
                ));
            }
        };
        let terminals: Vec<String> = Some(terminal)
            .into_iter()
            .filter(|terminal| !terminal.is_empty())
            .collect();
        match self
            .terminate_session_runtime_checked(session, &terminals)
            .await
        {
            Ok(()) if complete => {
                self.store.clear_session_intentional_close(session).await;
            }
            Ok(()) => {}
            Err(err) => self.logf(&format!("finishing the close of session {session}: {err}")),
        }
    }
}

/// The step where the launch was cut. None when one failed: its error says so already.
fn unfinished_step(launch: SessionLaunch) -> Option<(usize, LaunchStep)> {
    if launch.steps.iter().any(|step| step.state == "failed") {
        return None;
    }
    let done = launch.steps.iter().take_while(|step| step.state == "done");
    let cut = done.count().min(launch.steps.len().checked_sub(1)?);
    launch.steps.into_iter().enumerate().nth(cut)
}
