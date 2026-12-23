use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::bus::Event;
use attn_rt::{CancelCtx, pausepoint};

use super::Daemon;
use super::projections::*;
use super::websocket::WsClient;
use crate::pausepoints;
use crate::pty::{Error, Observation};
use crate::store::{LaunchStep, SessionClose};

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
    pub waiting: Vec<Arc<WsClient>>,
}

impl Recovery {
    pub fn pending() -> Recovery {
        Recovery {
            recovering: true,
            waiting: Vec::new(),
        }
    }

    pub fn holds_back(&mut self, client: &Arc<WsClient>) -> bool {
        if self.recovering {
            self.waiting.push(client.clone());
        }
        self.recovering
    }
}

impl Daemon {
    pub fn is_recovering(&self) -> bool {
        self.recovery.lock().recovering
    }

    pub async fn startup_recovery(self: &Arc<Self>, previous: PreviousRun) {
        pausepoint::at(pausepoints::DAEMON_STARTUP_RECOVERY).await;
        if self.stopping() {
            return self.logf(
                "startup recovery skipped: the daemon is stopping; the next daemon recovers",
            );
        }
        self.recover_sessions(Arc::new(previous)).await;
        let waiting = {
            let mut recovery = self.recovery.lock();
            recovery.recovering = false;
            std::mem::take(&mut recovery.waiting)
        };
        for client in waiting {
            self.send_initial_state(&client).await;
        }
        let d = self.clone();
        self.life
            .go("validateSharedPTYHostAfterRecovery", async move {
                let (ctx, _done) = d.life.ctx().with_timeout(SHARED_HOST_PROBE_TIMEOUT);
                if let Err(err) = d.backend.probe(&ctx).await {
                    d.logf(&format!("terminal host: {err}"));
                }
            });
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
            Err(err) => {
                self.logf(&format!("PTY recovery failed: {err}"));
                false
            }
        }
    }

    /// What the daemon finds in its store before any client can reach it.
    pub async fn previous_run(&self) -> Result<PreviousRun, String> {
        let stored = self.store.list().await.map_err(|err| err.to_string())?;
        Ok(PreviousRun {
            sessions: stored.into_iter().map(|session| session.id).collect(),
            recovery_began: self.clock.wall(),
        })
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
            if self.stopping() {
                return;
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
        if self.stopping() {
            return 0;
        }
        let ctx = CancelCtx::background();
        let teardowns = self.store.session_teardowns().await.unwrap_or_default();
        let closing: BTreeSet<&String> = teardowns.iter().map(|(session, _)| session).collect();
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
            self.finish_interrupted_close(session, &teardowns, complete)
                .await;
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
        let _gate = self.lifecycles.lock(id).await;
        if self.lifecycles.closing(id) || self.lifecycles.launching(id) {
            return true;
        }
        let Ok(Some(session)) = self.store.get(id).await else {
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
        match session.launch.map(unfinished_step) {
            Some(Some(step)) => self.fail_launch_step(id, step, LAUNCH_CUT).await,
            Some(None) => {}
            None if session.exit.is_some() || session.state == "recoverable" => {}
            None => {
                self.logf(&format!(
                    "recovery: session {id} has no running terminal; it is recoverable"
                ));
                let fact = Event::new(SESSION_STATE_CHANGED, id);
                self.recover_runtime(id, "recoverable", false, fact).await;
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

    pub async fn recover_runtime(&self, session: &str, state: &str, live: bool, fact: Event) {
        let saved = self
            .store
            .save_session_runtime(session, state, live, None, vec![fact])
            .await;
        match saved {
            Ok(true) => self.announce_committed().await,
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
        }
        let claim = Observation {
            source: info.last_signal_source,
            claim: info.last_signal_claim,
            at: attn_rt::golang::parse_rfc3339(&info.last_signal_at),
        };
        self.handle_pty_state(terminal, &claim).await;
    }

    async fn recover_live_session(&self, id: &str) {
        let _gate = self.lifecycles.lock(id).await;
        if self.lifecycles.closing(id) || self.lifecycles.launching(id) {
            return;
        }
        let _monitor = self.monitors.lock(id.to_string()).await;
        let Ok(Some(session)) = self.store.get(id).await else {
            return;
        };
        if !session.live && session.exit.is_none() {
            let fact = Event::new(SESSION_LIVE_CHANGED, id);
            self.recover_runtime(id, &session.state, true, fact).await;
        }
        if session.launch.and_then(unfinished_step).is_some() {
            self.end_launch(id).await;
        }
    }

    async fn finish_interrupted_close(
        self: &Arc<Self>,
        session: &str,
        teardowns: &[(String, String)],
        complete: bool,
    ) {
        if self.lifecycles.closing(session) {
            return;
        }
        if matches!(self.store.get(session).await, Ok(Some(_))) {
            let closed = SessionClose {
                by: "attn".into(),
                reason: String::new(),
                fallback_label: String::new(),
            };
            return match self.begin_session_close(session, closed, None).await {
                Ok(teardown) => self.terminate_session_async(teardown).await,
                Err(err) => self.logf(&format!("finishing the close of session {session}: {err}")),
            };
        }
        let gate = self.lifecycles.lock(session).await;
        let Some(_closing) = self.lifecycles.begin_closing(session) else {
            return;
        };
        drop(gate);
        let terminals: Vec<String> = teardowns
            .iter()
            .filter(|(id, terminal)| id == session && !terminal.is_empty())
            .map(|(_, terminal)| terminal.clone())
            .collect();
        match self
            .terminate_session_runtime_checked(session, &terminals)
            .await
        {
            Ok(()) if complete => {
                let _ = self.store.clear_session_teardown(session).await;
            }
            Ok(()) => {}
            Err(err) => self.logf(&format!("finishing the close of session {session}: {err}")),
        }
    }
}

/// None when the launch failed: its error says so already.
fn unfinished_step(steps: Vec<LaunchStep>) -> Option<LaunchStep> {
    steps.into_iter().find(|step| step.state != "failed")
}
