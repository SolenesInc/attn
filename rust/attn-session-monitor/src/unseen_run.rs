use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::sessionstate::{self, Reason, Resolution};
use attn_protocol::go_values::STATE_WORKING;

use crate::evidence::resolution_detail;
use crate::registry::{Evidence, Locked, Monitor};
use crate::state::{Cause, Change, Origin};
use crate::trace::STATE_SOURCE_RESOLVER;

impl Locked<'_> {
    pub(crate) fn record_unseen_run(&mut self, evidence: &Evidence, now: SystemTime) {
        if !self.policy.replays_states || self.state.state == STATE_WORKING {
            return;
        }
        let policy = sessionstate::policy_for(&self.policy.signals);
        let resolution =
            sessionstate::resolve(&evidence.terminal, &evidence.conversation, &policy, now);
        if resolution.state == Some(STATE_WORKING) && resolution.reason != Reason::HeartbeatBusy {
            self.unseen_run = Some(resolution);
        }
    }
}

impl Monitor {
    pub(crate) fn forget_unseen_run(self: &Arc<Self>, run: Option<&Resolution>) {
        let mut locked = self.lock();
        if locked.unseen_run.as_ref() == run {
            locked.unseen_run = None;
        }
    }
}

pub(crate) fn resolver_change(
    resolution: &Resolution,
    completion: i64,
    judged_through: Option<SystemTime>,
) -> Change {
    let state = resolution.state.unwrap_or_default();
    let mut change = Change::new(state, Cause::ResolverObservation(resolution.reason));
    change.origin = Origin {
        source: STATE_SOURCE_RESOLVER.into(),
        detail: resolution_detail(resolution),
        observed_at: None,
    };
    change.server_completion = completion;
    change.judged_through = judged_through;
    change
}
