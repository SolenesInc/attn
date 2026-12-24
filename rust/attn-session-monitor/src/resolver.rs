use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::sessionstate;

use crate::pausepoints;
use crate::registry::{Evidence, Locked, Monitor, Registry};

pub const RESOLVER_TIMER: &str = "session-resolver";

impl Monitor {
    pub fn resolve_soon(self: &Arc<Self>) {
        self.lock().resolve_soon();
    }

    async fn resolve(self: &Arc<Self>, now: SystemTime) -> Option<SystemTime> {
        let (evidence, policy, observed) = {
            let locked = self.lock();
            let evidence = Evidence {
                terminal: locked.watch.terminal.lock().clone(),
                conversation: locked.evidence.clone(),
            };
            let policy = sessionstate::policy_for(&locked.policy.signals);
            let resolution =
                sessionstate::resolve(&evidence.terminal, &evidence.conversation, &policy, now);
            let pending =
                sessionstate::classifier_verdict_pending(&evidence.conversation, &policy, now);
            let dwell = sessionstate::dwell_for(
                resolution.state.unwrap_or_default(),
                &evidence.terminal,
                &evidence.conversation,
                &policy,
            );
            let observed = Resolved {
                current: locked.state.state.clone(),
                unseen_run: locked.unseen_run.clone(),
                resolution,
                completion: match pending {
                    true => 0,
                    false => locked.completions.observed,
                },
                judged_through: locked.judged.observed,
                dwell,
            };
            (evidence, policy, observed)
        };
        if !self.publish_resolution(observed).await {
            return None;
        }
        sessionstate::next_change(&evidence.terminal, &evidence.conversation, &policy, now)
    }
}

/// One resolution, and what the monitor knew when it was made.
pub(crate) struct Resolved {
    pub current: String,
    pub unseen_run: Option<sessionstate::Resolution>,
    pub resolution: sessionstate::Resolution,
    pub completion: i64,
    pub judged_through: Option<SystemTime>,
    pub dwell: std::time::Duration,
}

impl Locked<'_> {
    pub(crate) fn resolve_soon(&mut self) {
        self.resolve_at = Some(SystemTime::UNIX_EPOCH);
        self.monitor.registry.rearm();
    }
}

impl Registry {
    /// A wake that is queued already covers this one, whose hold is dropped here. Once the resolver has ended every hold is.
    pub(crate) fn rearm(&self) {
        let _ = self.wake.try_send(self.host.clock().hold());
    }

    fn next(&self) -> Option<SystemTime> {
        let monitors = self.each();
        monitors.iter().filter_map(|m| m.lock().resolve_at).min()
    }

    /// Resolves what is due, then sleeps until the next change or a wake, whose hold lasts until its pass is done.
    pub async fn run(self: &Arc<Self>) {
        let Some(mut woken) = self.woken.lock().take() else {
            return;
        };
        let (life, clock) = (self.host.life(), self.host.clock());
        let mut resolved = None;
        loop {
            attn_rt::pausepoint::at(pausepoints::SESSION_RESOLVER_PASS).await;
            let pass = life.run("runSessionResolver", self.resolve_due(clock.wall()));
            if pass.await.is_none() {
                return;
            }
            let _timer = self.next().map(|at| {
                let after = at.duration_since(clock.wall()).unwrap_or_default();
                let registry = self.clone();
                life.after_func(clock, RESOLVER_TIMER, after, move || {
                    Box::pin(async move { registry.rearm() })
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

    pub async fn resolve_due(&self, now: SystemTime) {
        for monitor in self.each() {
            let due = monitor.lock().resolve_at.take_if(|at| *at <= now);
            if due.is_none() {
                continue;
            }
            let next = monitor.resolve(now).await;
            let mut locked = monitor.lock();
            locked.resolve_at = locked.resolve_at.or(next);
        }
    }
}
