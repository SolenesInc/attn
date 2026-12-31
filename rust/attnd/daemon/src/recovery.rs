use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::config;
use attn_harness::harness::RecoverPoint;
use attn_protocol::SessionState;
use attn_rt::bus::Event;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::session_lifecycle::SessionPhase;
use attn_terminals::ptybackend::RecoveryReport;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::prelude::*;
use crate::steps;
use attnd_base::daemon::facts::SESSION_RECONCILED;
use attnd_base::daemon::recovery::{Missing, Settling};
use attnd_base::monitor::decode_pending;
use attnd_base::pausepoints;
use attnd_base::sessions::adopt_terminal::Adoption;
use attnd_base::sessions::recovered_evidence::LiveTerminal;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::recovery::{PreviousRun, Recovery};
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;

// Go's own numbers, unmeasured there too.
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(10);

const RETRY_TIMEOUT: Duration = Duration::from_secs(5);

const STARTUP_RETRIES: usize = 2;

const STARTUP_RETRY_DELAY: Duration = Duration::from_millis(500);

const DEFERRED_RECOVERY_ATTEMPTS: usize = 3;

const DEFERRED_RECOVERY_RETRY_INTERVAL: Duration = Duration::from_secs(10);

const SHARED_HOST_PROBE_TIMEOUT: Duration = Duration::from_secs(20);

const WORKER_RECOVERY_PARTIAL: &str = "worker_recovery_partial";

const STALE_SESSIONS_PRUNED: &str = "stale_sessions_pruned";

const STALE_SESSION_MISSING_WORKER: &str = "stale_session_missing_worker";

/// What a pass of recovery did to the sessions.
#[derive(Default)]
pub struct Reconciled {
    settlings: HashMap<Settling, usize>,
    changed: Vec<String>,
}

impl Reconciled {
    pub fn note(&mut self, session: &str, settling: Settling) {
        *self.settlings.entry(settling).or_default() += 1;
        let changed = [
            Settling::Adopted,
            Settling::StateUpdated,
            Settling::Recoverable,
            Settling::Reaped,
        ];
        if changed.contains(&settling) {
            self.changed.push(session.into());
        }
    }

    pub fn count(&self, settling: Settling) -> usize {
        self.settlings.get(&settling).copied().unwrap_or_default()
    }

    fn found_something(&self) -> bool {
        let mut found = self.settlings.keys();
        found.any(|settling| *settling != Settling::Unchanged)
    }

    /// How many sessions need a later pass.
    fn unsettled(&self) -> usize {
        self.count(Settling::LivenessUnknown)
            + self.count(Settling::LikelyAlive)
            + self.count(Settling::MissingMetadata)
            + self.count(Settling::UpdatedSince)
            + self.count(Settling::HostIncomplete)
            + self.count(Settling::CloseWaits)
    }

    fn summary(&self) -> String {
        let recoverable = self.count(Settling::Recoverable);
        format!(
            "created={} state_updated={} marked_recoverable={recoverable} reaped={} skipped_idle={} skipped_recent={} likely_alive={} liveness_unknown={} missing_metadata={}",
            self.count(Settling::Adopted),
            self.count(Settling::StateUpdated) + recoverable,
            self.count(Settling::Reaped),
            self.count(Settling::HostIncomplete),
            self.count(Settling::UpdatedSince),
            self.count(Settling::LikelyAlive),
            self.count(Settling::LivenessUnknown),
            self.count(Settling::MissingMetadata),
        )
    }
}

/// A warning of the app: how many sessions recovery settled so, with the words before and after the number.
type Warning = (Settling, &'static str, &'static str, &'static str);

const RECOVERABLE: Warning = (
    Settling::Recoverable,
    STALE_SESSION_MISSING_WORKER,
    "",
    "sessions can be recovered from a previous daemon run.",
);

const REAPED: Warning = (
    Settling::Reaped,
    STALE_SESSIONS_PRUNED,
    "Removed ",
    "non-recoverable sessions from a previous daemon run.",
);

const STARTUP_WARNINGS: [Warning; 7] = [
    (
        Settling::HostIncomplete,
        WORKER_RECOVERY_PARTIAL,
        "Deferred marking ",
        "tracked sessions idle because PTY recovery was incomplete.",
    ),
    RECOVERABLE,
    REAPED,
    (
        Settling::MissingMetadata,
        WORKER_RECOVERY_PARTIAL,
        "Recovered workers were missing metadata for ",
        "sessions.",
    ),
    (
        Settling::LikelyAlive,
        WORKER_RECOVERY_PARTIAL,
        "Retained ",
        "sessions in non-idle state because worker liveness signals were still present.",
    ),
    (
        Settling::LivenessUnknown,
        WORKER_RECOVERY_PARTIAL,
        "Retained ",
        "sessions in non-idle state because worker liveness checks were inconclusive.",
    ),
    (
        Settling::UpdatedSince,
        WORKER_RECOVERY_PARTIAL,
        "Retained ",
        "sessions in non-idle state because they were updated after recovery started.",
    ),
];

const SETTLED_WARNINGS: [Warning; 2] = [RECOVERABLE, REAPED];

const DEFERRED_WARNINGS: [Warning; 2] = [
    (
        Settling::LivenessUnknown,
        WORKER_RECOVERY_PARTIAL,
        "Deferred stale-session idle demotion for ",
        "sessions because liveness checks remained inconclusive.",
    ),
    (
        Settling::UpdatedSince,
        WORKER_RECOVERY_PARTIAL,
        "Deferred stale-session idle demotion for ",
        "sessions that were updated after recovery began.",
    ),
];

/// What one look for the terminal host's terminals found, also when it was cut short.
pub struct HostRecovery {
    report: RecoveryReport,
    err: Option<String>,
}

impl HostRecovery {
    fn complete(&self) -> bool {
        self.err.is_none() && self.report.missing == 0 && self.report.failed == 0
    }

    fn summary(&self) -> String {
        let found = &self.report;
        format!(
            "recovered={} pruned={} missing={} failed={}",
            found.recovered, found.pruned, found.missing, found.failed
        )
    }

    fn shortfall(&self) -> String {
        format!(
            "incomplete: err={} missing={} failed={}",
            self.err.as_deref().unwrap_or("<nil>"),
            self.report.missing,
            self.report.failed
        )
    }
}

#[methods]
impl Recovery {
    pub fn pending() -> Recovery {
        Recovery {
            recovering: true,
            terminals_found: false,
            terminals_ready: CancellationToken::new(),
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

#[methods]
impl Daemon {
    pub fn is_recovering(&self) -> bool {
        self.recovery.lock().recovering
    }

    /// Whether attn knows which terminals of the run before it still run. True before the rest of the recovery is over.
    pub fn terminals_found(&self) -> bool {
        self.recovery.lock().terminals_found
    }

    /// Whether each terminal of the run before has moved to a host of this build, or stays on the one it has.
    pub fn terminals_ready(&self) -> bool {
        self.recovery.lock().terminals_ready.is_cancelled()
    }

    pub fn set_terminals_ready(&self) {
        self.recovery.lock().terminals_ready.cancel();
    }

    /// Returns once the terminals are ready, before the rest of the recovery is over.
    pub fn terminals_made_ready(&self) -> WaitForCancellationFutureOwned {
        self.recovery
            .lock()
            .terminals_ready
            .clone()
            .cancelled_owned()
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
    async fn recover_pty_backend(&self, limit: Duration) -> HostRecovery {
        let (ctx, _done) = CancelCtx::background().with_timeout(limit);
        match self.backend.recover(&ctx).await {
            Ok(report) => HostRecovery { report, err: None },
            Err((report, err)) => HostRecovery {
                report,
                err: Some(err.to_string()),
            },
        }
    }

    /// What the daemon finds in its store before any client can reach it. A session of another machine is not its to settle.
    async fn previous_run(&self) -> PreviousRun {
        let mut sessions = BTreeSet::new();
        for session in self
            .store
            .across_profiles("startup recovery scans open sessions across all profiles")
            .sessions("")
            .await
        {
            let copied = self.store.session_host(session.id.as_str()).await;
            if session.host.is_none() && !copied.is_some_and(|(_, copied)| copied) {
                sessions.insert(session.id.into_inner());
            }
        }
        PreviousRun {
            sessions,
            recovery_began: self.clock.wall(),
        }
    }

    async fn recover_sessions(self: &Arc<Self>, previous: Arc<PreviousRun>) {
        let first = self.recover_pty_backend(RECOVERY_TIMEOUT).await;
        if let Some(err) = &first.err {
            self.logf(&format!("PTY backend recovery failed: {err}"));
            self.add_warning(
                WORKER_RECOVERY_PARTIAL,
                &format!("PTY recovery failed: {err}"),
            );
        } else {
            self.logf(&format!("PTY recovery summary: {}", first.summary()));
            if first.report.missing > 0 {
                self.add_warning(
                    WORKER_RECOVERY_PARTIAL,
                    &format!(
                        "PTY recovery skipped {} workers due to transient unavailability.",
                        first.report.missing
                    ),
                );
            }
        }
        let mut complete = first.complete();
        if complete {
            self.sweep_adapter_terminals().await;
        }
        let ctx = CancelCtx::background();
        self.recover_harnesses(&ctx, RecoverPoint::Processes).await;
        for attempt in 1..=STARTUP_RETRIES {
            if complete {
                break;
            }
            if attempt > 1 {
                attn_rt::realtime::io_sleep(STARTUP_RETRY_DELAY).await;
            }
            let retry = self.recover_pty_backend(RETRY_TIMEOUT).await;
            complete = retry.complete();
            self.logf(&match complete {
                true => format!(
                    "PTY recovery stabilized after retry {attempt}: {}",
                    retry.summary()
                ),
                false => format!("PTY recovery retry {attempt} {}", retry.shortfall()),
            });
        }
        if !complete {
            pausepoint::at(pausepoints::DAEMON_TERMINAL_HOST_SILENT).await;
        }
        let reconciled = self.reconcile_sessions(&previous, complete, complete).await;
        if reconciled.found_something() {
            self.logf(&format!(
                "worker session reconciliation summary: {}",
                reconciled.summary()
            ));
        }
        self.warn_of(&reconciled, &STARTUP_WARNINGS);
        let unsettled = reconciled.unsettled();
        self.recover_harnesses(&ctx, RecoverPoint::Views).await;
        self.restore_transcript_watchers().await;
        self.replay_pending_conversations().await;
        self.stop_terminals_without_session().await;
        self.publish_sessions_reconciled(reconciled).await;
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
            let retry = self.recover_pty_backend(RETRY_TIMEOUT).await;
            let complete = retry.complete();
            if complete || attempt == DEFERRED_RECOVERY_ATTEMPTS {
                let reconciled = self.reconcile_sessions(previous, complete, true).await;
                self.warn_of(&reconciled, &SETTLED_WARNINGS);
                if !complete {
                    self.add_warning(
                        WORKER_RECOVERY_PARTIAL,
                        &format!(
                            "Forced stale-session reconciliation after {DEFERRED_RECOVERY_ATTEMPTS} deferred PTY recovery attempts (missing={} failed={}).",
                            retry.report.missing, retry.report.failed
                        ),
                    );
                }
                self.warn_of(&reconciled, &DEFERRED_WARNINGS);
                self.logf(&format!(
                    "deferred worker reconciliation: marked_recoverable={} reaped={}",
                    reconciled.count(Settling::Recoverable),
                    reconciled.count(Settling::Reaped)
                ));
                let unsettled = reconciled.unsettled();
                self.publish_sessions_reconciled(reconciled).await;
                if unsettled > 0 {
                    self.logf(&format!("recovery: {unsettled} sessions stay unsettled"));
                }
                if let Some(home) = self.role.context() {
                    self.revive_recoverable_agents(&home, "").await;
                }
                return;
            }
            self.logf(&format!(
                "deferred PTY recovery attempt {attempt} {}",
                retry.shortfall()
            ));
        }
    }

    fn warn_of(&self, reconciled: &Reconciled, warnings: &[Warning]) {
        for (settling, code, before, after) in warnings {
            let count = reconciled.count(*settling);
            if count > 0 {
                self.add_warning(code, &format!("{before}{count} {after}"));
            }
        }
    }

    async fn publish_sessions_reconciled(&self, reconciled: Reconciled) {
        let changed = reconciled.changed.into_iter();
        let facts: Vec<Event> = changed
            .map(|session| Event::new(SESSION_RECONCILED, &session))
            .collect();
        if !facts.is_empty() {
            #[expect(
                clippy::disallowed_methods,
                reason = "one fact for each session, after all the writes that reconciled it"
            )]
            self.publish_facts(facts).await;
        }
    }

    /// Brings the sessions of the previous run in line with the terminals that still run. Clients open, close and revive
    /// sessions beside it, so it changes one only under the session's lock.
    async fn reconcile_sessions(
        self: &Arc<Self>,
        previous: &PreviousRun,
        complete: bool,
        settle: bool,
    ) -> Reconciled {
        let ctx = CancelCtx::background();
        let closing = self.store.session_teardown_intent_ids().await;
        let mut live = HashSet::new();
        let mut reconciled = Reconciled::default();
        let mut linked = HashSet::new();
        for terminal in self.backend.terminal_ids() {
            let Some(session) = self.terminals.showing(&terminal) else {
                self.logf(&format!("worker reconciliation left runtime {terminal} to the orphan prune: no session owns it"));
                continue;
            };
            if self.adapter_terminal(&terminal).await {
                linked.insert(session);
                continue;
            }
            if !closing.iter().any(|id| id.as_str() == session) {
                let recovered = self.recover_live_terminal(&ctx, &session, &terminal);
                reconciled.note(&session, recovered.await);
            }
            live.insert(session);
        }
        let mut settled: HashSet<String> = live.union(&linked).cloned().collect();
        for session in &closing {
            let shown = live.contains(session.as_str());
            let waits = !complete
                && self
                    .store
                    .across_profiles("startup recovery checks whether a closing session is stored")
                    .session(session.as_str())
                    .await
                    .is_some();
            let left_alone = waits
                || linked.contains(session.as_str())
                || !self.closes_on("", session.as_str()).await;
            if !shown && left_alone {
                continue;
            }
            let running = self.backend.terminal_ids();
            let closed = self.finish_interrupted_close(session.as_str(), shown, complete, &running);
            reconciled.note(session.as_str(), closed.await);
            settled.insert(session.as_str().to_owned());
        }
        for session in &previous.sessions {
            if settled.contains(session) {
                continue;
            }
            let terminals = self.terminals.of(session);
            let running = match terminals.first() {
                Some(terminal) => self.backend.session_likely_alive(&ctx, terminal).await,
                None => Ok(false),
            };
            let missing = Missing {
                running: running.map_err(|err| err.to_string()),
                settle,
                asked: None,
            };
            let recovered = self.recover_missing_session(previous, session, missing);
            reconciled.note(session, recovered.await);
        }
        reconciled
    }

    /// The sessions of the machine whose close was not finished. "" is this machine.
    pub async fn interrupted_closes_on(&self, outpost: &str) -> Vec<String> {
        let mut closes = Vec::new();
        for session in self.store.session_teardown_intent_ids().await {
            if self.closes_on(outpost, session.as_str()).await {
                closes.push(session.into_inner());
            }
        }
        closes
    }

    /// Whether a cut close of the session is finished for this machine, or for the outpost that runs it. A copy's close
    /// is its home's to finish.
    async fn closes_on(&self, outpost: &str, session: &str) -> bool {
        match self.store.session_host(session).await {
            None => outpost.is_empty(),
            Some((host, copied)) => !copied && self.machine_for(&host).outpost() == outpost,
        }
    }

    pub async fn recover_missing_session(
        self: &Arc<Self>,
        previous: &PreviousRun,
        id: &str,
        missing: Missing<'_>,
    ) -> Settling {
        let _lease = self.lock_session_lifecycle(id).await;
        if missing
            .asked
            .is_some_and(|(_, terminals)| self.terminals.of(id) != terminals)
        {
            return Settling::UpdatedSince;
        }
        if self.session_teardown_in_flight(id) || self.sessions.lifecycles().launch_active(id) {
            return Settling::Unchanged;
        }
        let passed_over = [
            SessionPhase::Closing,
            SessionPhase::Closed,
            SessionPhase::Launching,
            SessionPhase::Hidden,
        ];
        if passed_over.contains(&self.session_lifecycle_phase(id).await) || self.hidden(id).await {
            return Settling::Unchanged;
        }
        let Some(session) = self
            .store
            .across_profiles("startup recovery inspects the missing session by id")
            .session(id)
            .await
        else {
            return Settling::Unchanged;
        };
        if self.server_owns(id).await {
            return Settling::Unchanged;
        }
        let updated = attn_rt::golang::parse_rfc3339(&session.state_updated_at);
        if updated.is_some_and(|at| at > previous.recovery_began)
            || self.terminals.started_after(id, previous.recovery_began)
        {
            return Settling::UpdatedSince;
        }
        match missing.running {
            Err(err) => {
                self.logf(&format!(
                    "worker liveness probe failed for session {id}: {err}"
                ));
                return Settling::LivenessUnknown;
            }
            Ok(true) => return Settling::LikelyAlive,
            Ok(false) if !missing.settle => return Settling::HostIncomplete,
            Ok(false) => {}
        }
        self.release_exited_crew_binding(id).await;
        if self
            .store
            .across_profiles("startup recovery checks whether the missing session already exited")
            .session_exit(id)
            .await
            .is_some()
        {
            return Settling::Unchanged;
        }
        if !self.can_revive_session(&session).await {
            self.remove_reaped_session(id).await;
            return Settling::Reaped;
        }
        if session.state == SessionState::Recoverable {
            return Settling::Unchanged;
        }
        let place = match missing.asked {
            Some((outpost, _)) => format!("outpost {outpost}"),
            None => "this machine".into(),
        };
        self.logf(&format!(
            "recovery: session {id} has no running terminal on {place}; it is recoverable"
        ));
        self.recover_session_state(id).await;
        Settling::Recoverable
    }

    pub async fn stop_terminals_without_session(self: &Arc<Self>) {
        for terminal in self.backend.terminal_ids() {
            let owner = self.terminals.owner(&terminal).unwrap_or_default();
            let closing = !owner.is_empty() && self.session_teardown_in_flight(&owner);
            let kept = self.terminals.showing(&terminal).is_some()
                || closing
                || self.adapter_terminal(&terminal).await
                || self.conversation_awaits_session(&terminal).await;
            if !kept {
                self.logf(&format!(
                    "recovery stops terminal {terminal}: no open session shows it"
                ));
                if let Err(err) = self.remove_pty_session(&terminal).await {
                    self.logf(&format!(
                        "pruning terminal {terminal} without a session failed: {err}"
                    ));
                }
            }
        }
    }

    /// Whether a conversation that the terminal's agent reported waits for a session to take it.
    async fn conversation_awaits_session(&self, terminal: &str) -> bool {
        let pending = self.store.pending_session_conversations().await;
        let mut pending = pending.values().flat_map(|raw| decode_pending(raw));
        pending.any(|saved| saved.conversation.terminal.as_str() == terminal)
    }

    async fn recover_live_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        terminal: &str,
    ) -> Settling {
        let info = match self.backend.session_info(ctx, terminal).await {
            Ok(info) => {
                self.terminals.set_title(terminal, info.title.clone());
                Some(info)
            }
            Err(err) => {
                self.logf(&format!(
                    "worker reconciliation: terminal {terminal}: {err}"
                ));
                None
            }
        };
        let live = LiveTerminal {
            terminal: terminal.into(),
            info,
        };
        if self
            .store
            .across_profiles("terminal recovery checks whether the live terminal has a session")
            .session(id)
            .await
            .is_none()
        {
            return self.settle_unstored(id, live).await;
        }
        let _lease = self.lock_session_lifecycle(id).await;
        if self.session_teardown_in_flight(id) || self.sessions.lifecycles().launch_active(id) {
            return Settling::Unchanged;
        }
        let session = self
            .store
            .across_profiles("terminal recovery reads the open session for a live terminal")
            .session(id)
            .await;
        pausepoint::at(pausepoints::RECOVERED_TERMINAL_READ).await;
        match session {
            Some(session) if self.resume_monitor(&session, live).await => Settling::StateUpdated,
            _ => Settling::Unchanged,
        }
    }

    /// A running terminal shows a session that is not stored as open.
    async fn settle_unstored(self: &Arc<Self>, id: &str, live: LiveTerminal) -> Settling {
        let maintenance = &self.repositories.maintenance;
        let _protection = maintenance
            .protect_from_automatic_cleanup(&CancelCtx::background())
            .await;
        let _lease = self.lock_session_lifecycle(id).await;
        if self.session_teardown_in_flight(id)
            || self.sessions.lifecycles().launch_active(id)
            || self
                .store
                .across_profiles("terminal recovery rechecks whether the session was stored")
                .session(id)
                .await
                .is_some()
        {
            return Settling::Unchanged;
        }
        if self.store.session_closed(id).await {
            self.logf(&format!(
                "worker reconciliation stopped runtime {id}: its session is closed"
            ));
            self.terminate_session(id, libc::SIGTERM).await;
            return Settling::Unchanged;
        }
        match self.adopt_live_terminal(id, live).await {
            Adoption::Unknown => Settling::MissingMetadata,
            Adoption::Passed => Settling::Unchanged,
            Adoption::Adopted => Settling::Adopted,
        }
    }

    /// A close that the daemon was stopped in goes on, whether or not its session is still stored as open. While the terminal
    /// host does not answer, one whose terminals were not found waits for a later pass.
    pub async fn finish_interrupted_close(
        self: &Arc<Self>,
        session: &str,
        shown: bool,
        complete: bool,
        running: &[String],
    ) -> Settling {
        let stored = self
            .store
            .across_profiles("interrupted close recovery checks whether the session is stored")
            .session(session)
            .await
            .is_some();
        let closed = match stored {
            true => Settling::Reaped,
            false => Settling::Unchanged,
        };
        let Some(teardown) = self.resume_session_teardown(session).await else {
            return if shown { closed } else { Settling::Unchanged };
        };
        if shown || teardown.runs_in(running) {
            self.terminate_session_async(teardown, libc::SIGTERM).await;
            return closed;
        }
        if !complete {
            return Settling::CloseWaits;
        }
        match self.finish_resumed_teardown(teardown).await {
            true => closed,
            false => Settling::Unchanged,
        }
    }
}
