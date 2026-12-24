use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::clock::Hold;
use attn_rt::{Clock, Lifetime};
use parking_lot::Mutex;
use tokio::sync::mpsc;

use crate::pty::Observation;

pub const RESOLVER_TIMER: &str = "session-resolver";

// Go's sessionstate.Shell: how long a shell's "a command runs" stays true without being repeated.
const SHELL_HEARTBEAT_TTL: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Claim {
    Busy,
    Settled,
    ApprovalPending,
    NeedsInput,
    StopFailed,
}

#[derive(Clone, Debug)]
struct Signal {
    claim: Claim,
    observed_at: SystemTime,
}

/// The part of Go's evidence a shell can have: no turns, tools, hooks or classifier.
#[derive(Clone, Debug, Default)]
struct Evidence {
    heartbeat: Option<Signal>,
    program_status: Option<Signal>,
    exited: bool,
}

fn program_status_claim(claim: &str) -> Option<Claim> {
    match claim {
        "working" => Some(Claim::Busy),
        "blocked_permission" => Some(Claim::ApprovalPending),
        "blocked" | "blocked_question" | "blocked_auth" => Some(Claim::NeedsInput),
        "error" => Some(Claim::StopFailed),
        "done" | "idle" => Some(Claim::Settled),
        _ => None,
    }
}

fn resolve(evidence: &Evidence, now: SystemTime) -> Option<&'static str> {
    if evidence.exited {
        return Some("idle");
    }
    if let Some(status) = &evidence.program_status {
        return Some(match status.claim {
            Claim::Busy => "working",
            Claim::ApprovalPending | Claim::NeedsInput => "pending_approval",
            Claim::StopFailed => "waiting_input",
            Claim::Settled => "idle",
        });
    }
    let heartbeat = evidence.heartbeat.as_ref()?;
    match heartbeat.claim {
        Claim::Busy
            if now
                .duration_since(heartbeat.observed_at)
                .unwrap_or_default()
                <= SHELL_HEARTBEAT_TTL =>
        {
            Some("working")
        }
        Claim::Busy => None,
        _ => Some("idle"),
    }
}

fn next_change(evidence: &Evidence, now: SystemTime) -> Option<SystemTime> {
    let at =
        evidence.heartbeat.as_ref()?.observed_at + SHELL_HEARTBEAT_TTL + Duration::from_nanos(1);
    (at > now && resolve(evidence, at) != resolve(evidence, now)).then_some(at)
}

#[derive(Default)]
struct Monitor {
    evidence: Evidence,
    resolve_at: Option<SystemTime>,
}

pub struct Registry {
    clock: Clock,
    monitors: Mutex<HashMap<String, Monitor>>,
    wake: mpsc::Sender<Hold>,
    woken: Mutex<Option<mpsc::Receiver<Hold>>>,
}

impl Registry {
    pub fn new(clock: Clock) -> Registry {
        let (wake, woken) = mpsc::channel(1);
        Registry {
            clock,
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
        self.update(session, |evidence| evidence.exited = true);
    }

    pub fn restart(&self, session: &str) {
        self.update(session, |evidence| *evidence = Evidence::default());
    }

    pub fn record_pty(&self, session: &str, observation: &Observation) {
        let at = observation.at.unwrap_or_else(|| self.clock.wall());
        let signal = |claim| {
            Some(Signal {
                claim,
                observed_at: at,
            })
        };
        match (observation.source.as_str(), observation.claim.as_str()) {
            ("program_status", claim) => {
                let status = program_status_claim(claim);
                self.update(session, |evidence| {
                    evidence.heartbeat = None;
                    evidence.program_status = status.and_then(signal);
                });
            }
            ("heartbeat", "busy") => {
                self.update(session, |evidence| evidence.heartbeat = signal(Claim::Busy))
            }
            ("heartbeat", "unclassified") => {}
            ("heartbeat", _) => self.update(session, |evidence| {
                evidence.heartbeat = signal(Claim::Settled)
            }),
            _ => {}
        }
    }

    fn update(&self, session: &str, mutate: impl FnOnce(&mut Evidence)) {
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
            monitor.resolve_at = next_change(&monitor.evidence, now);
            (session.clone(), resolve(&monitor.evidence, now))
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
