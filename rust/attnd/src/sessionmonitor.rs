use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::sessionstate::{
    self, Claim, ConversationEvidence, Policy, Reason, Source, TerminalEvidence,
};
use attn_rt::clock::Hold;
use attn_rt::{Clock, Lifetime};
use parking_lot::Mutex;
use tokio::sync::mpsc;

use attn_terminals::pty::{
    Observation, PROGRAM_BLOCKED, PROGRAM_BLOCKED_AUTH, PROGRAM_BLOCKED_PERMISSION,
    PROGRAM_BLOCKED_QUESTION, PROGRAM_DONE, PROGRAM_ERROR, PROGRAM_IDLE, PROGRAM_WORKING,
};

pub const RESOLVER_TIMER: &str = "session-resolver";

fn program_status_claim(claim: &str) -> Option<Claim> {
    match claim {
        PROGRAM_WORKING => Some(Claim::Busy),
        PROGRAM_BLOCKED_PERMISSION => Some(Claim::ApprovalPending),
        PROGRAM_BLOCKED | PROGRAM_BLOCKED_QUESTION | PROGRAM_BLOCKED_AUTH => {
            Some(Claim::NeedsInput)
        }
        PROGRAM_ERROR => Some(Claim::StopFailed),
        PROGRAM_DONE | PROGRAM_IDLE => Some(Claim::Settled),
        _ => None,
    }
}

/// A shell has no turns, tools, hooks or classifier, so only its terminal says something.
#[derive(Default)]
struct Monitor {
    evidence: TerminalEvidence,
    resolve_at: Option<SystemTime>,
}

impl Monitor {
    fn resolve(&self, policy: &Policy, now: SystemTime) -> Option<&'static str> {
        let conversation = ConversationEvidence::default();
        let resolved = sessionstate::resolve(&self.evidence, &conversation, policy, now);
        resolved
            .state
            .filter(|_| resolved.reason != Reason::NoEvidence)
    }

    fn next_change(&self, policy: &Policy, now: SystemTime) -> Option<SystemTime> {
        let conversation = ConversationEvidence::default();
        sessionstate::next_change(&self.evidence, &conversation, policy, now)
    }
}

pub struct Registry {
    clock: Clock,
    policy: Policy,
    monitors: Mutex<HashMap<String, Monitor>>,
    wake: mpsc::Sender<Hold>,
    woken: Mutex<Option<mpsc::Receiver<Hold>>>,
}

impl Registry {
    pub fn new(clock: Clock) -> Registry {
        let (wake, woken) = mpsc::channel(1);
        Registry {
            clock,
            policy: sessionstate::policy_for(&sessionstate::shell()),
            monitors: Mutex::default(),
            wake,
            woken: Mutex::new(Some(woken)),
        }
    }

    pub fn forget(&self, session: &str) {
        self.monitors.lock().remove(session);
        self.rearm();
    }

    /// Resolves again after the session's row changed under a resolution that could not be saved.
    pub fn resolve_soon(&self, session: &str) {
        self.update(session, |_| {});
    }

    pub fn record_exit(&self, session: &str) {
        let at = self.clock.wall();
        self.update(session, |evidence| {
            evidence.process = Some(sessionstate::Observation {
                source: Source::Process,
                claim: Claim::Exited,
                detail: String::new(),
                observed_at: at,
            });
            evidence.last_movement = Some(at);
        });
    }

    pub fn restart(&self, session: &str) {
        self.update(session, |evidence| *evidence = TerminalEvidence::default());
    }

    pub fn record_pty(&self, session: &str, observation: &Observation) {
        let at = observation.at;
        let seen = |source, claim| sessionstate::Observation {
            source,
            claim,
            detail: String::new(),
            observed_at: at,
        };
        let moved = |evidence: &mut TerminalEvidence, claim| {
            evidence.last_movement = Some(at);
            if claim == Some(Claim::Busy) {
                evidence.last_busy_at = Some(at);
            }
        };
        match (observation.source.as_str(), observation.claim.as_str()) {
            ("program_status", claim) => {
                let claim = program_status_claim(claim);
                self.update(session, |evidence| {
                    if claim.is_none() && evidence.program_status.is_none() {
                        return;
                    }
                    moved(evidence, claim);
                    evidence.heartbeat = None;
                    evidence.program_status = claim.map(|claim| seen(Source::ProgramStatus, claim));
                });
            }
            ("heartbeat", "unclassified") => {}
            ("heartbeat", claim) => {
                let claim = match claim {
                    "busy" => Claim::Busy,
                    _ => Claim::Settled,
                };
                self.update(session, |evidence| {
                    if evidence.program_status.is_some() {
                        return;
                    }
                    moved(evidence, Some(claim));
                    evidence.heartbeat = Some(seen(Source::Heartbeat, claim));
                });
            }
            _ => {}
        }
    }

    fn update(&self, session: &str, mutate: impl FnOnce(&mut TerminalEvidence)) {
        {
            let mut monitors = self.monitors.lock();
            let monitor = monitors.entry(session.to_string()).or_default();
            mutate(&mut monitor.evidence);
            monitor.resolve_at = Some(SystemTime::UNIX_EPOCH);
        }
        self.rearm();
    }

    /// A wake already queued covers this one, whose hold is dropped here. Once the resolver has ended every hold is.
    fn rearm(&self) {
        let _ = self.wake.try_send(self.clock.hold());
    }

    fn due(&self, now: SystemTime) -> Vec<(String, Option<&'static str>)> {
        let mut monitors = self.monitors.lock();
        let due = monitors
            .iter_mut()
            .filter(|(_, monitor)| monitor.resolve_at.is_some_and(|at| at <= now));
        due.map(|(session, monitor)| {
            monitor.resolve_at = monitor.next_change(&self.policy, now);
            (session.clone(), monitor.resolve(&self.policy, now))
        })
        .collect()
    }

    fn next(&self) -> Option<SystemTime> {
        self.monitors
            .lock()
            .values()
            .filter_map(|monitor| monitor.resolve_at)
            .min()
    }

    /// Resolves what is due, then sleeps until the next change or a wake. The wake's hold lasts until its pass is done.
    pub async fn run<F: Future<Output = ()>>(
        self: &Arc<Self>,
        life: &Lifetime,
        publish: impl Fn(String, &'static str) -> F,
    ) {
        let Some(mut woken) = self.woken.lock().take() else {
            return;
        };
        let mut resolved = None;
        loop {
            attn_rt::pausepoint::at(crate::pausepoints::SESSION_RESOLVER_PASS).await;
            if life.ended() {
                return;
            }
            for (session, state) in self.due(self.clock.wall()) {
                if let Some(state) = state {
                    publish(session, state).await;
                }
            }
            let _timer = self.next().map(|at| {
                let registry = Arc::downgrade(self);
                let after = at.duration_since(self.clock.wall()).unwrap_or_default();
                life.after_func(&self.clock, RESOLVER_TIMER, after, move || {
                    Box::pin(async move {
                        if let Some(registry) = registry.upgrade() {
                            registry.rearm();
                        }
                    })
                })
            });
            drop(resolved.take());
            tokio::select! {
                biased;
                () = life.done().cancelled() => return,
                wake = woken.recv() => resolved = wake,
            }
        }
    }
}
