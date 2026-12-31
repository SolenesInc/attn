use std::sync::Arc;
use std::time::SystemTime;

use attn_machine::statetrace::{DEFAULT_CAPACITY, Observation, Outcome, Ring};
use attn_protocol::SessionState;

use crate::registry::{Locked, Monitor};
use crate::state::{Change, Origin};
use crate::view::{CauseName, View};

pub const STATE_SOURCE_HOOK: &str = "hook_state";
pub const STATE_SOURCE_STOP_HOOK: &str = "hook_stop";
pub const STATE_SOURCE_CLASSIFIER: &str = "classifier";
pub const STATE_SOURCE_PLUGIN_DRIVER: &str = "plugin_driver";
pub const STATE_SOURCE_LINK: &str = "link";
pub const STATE_SOURCE_HOOK_NOTIFY: &str = "hook_notify";
pub const STATE_SOURCE_HOOK_STOP_FAILURE: &str = "hook_stop_failure";
pub const STATE_SOURCE_HOOK_COMPACTION: &str = "hook_compaction";
pub const STATE_SOURCE_PERMISSION_MODE: &str = "permission_mode";
pub const STATE_SOURCE_RESOLVER: &str = "resolver";

pub fn stamped(mut observed: Observation, now: SystemTime) -> Observation {
    let recorded_at = *observed.recorded_at.get_or_insert(now);
    observed.observed_at.get_or_insert(recorded_at);
    observed
}

pub fn change_observation(change: &Change, outcome: Outcome, reason: &str) -> Observation {
    let cause = change.cause.name();
    let source = match change.origin.source.as_str() {
        "" => cause,
        source => source,
    };
    Observation {
        source: source.into(),
        claim: change.state.as_str().to_owned(),
        detail: change.origin.detail.clone(),
        cause: cause.into(),
        outcome,
        reason: reason.into(),
        observed_at: change.origin.observed_at,
        ..Observation::default()
    }
}

impl Monitor {
    /// The harness has reported something of this run of the session.
    pub async fn reported(self: &Arc<Self>) {
        let view = {
            let mut locked = self.lock();
            if locked.first_report_at.is_some() {
                return;
            }
            locked.first_report_at = Some(locked.wall());
            locked.view()
        };
        self.publish(view).await;
    }

    pub fn trace(self: &Arc<Self>, observed: Observation) {
        let observed = stamped(observed, self.registry.host.clock().wall());
        let line = {
            let mut locked = self.lock();
            let line = observed.log_line(&locked.label);
            locked.record(observed);
            line
        };
        self.log(line);
    }

    pub fn trace_applied(self: &Arc<Self>, view: &View) {
        let line = {
            let mut locked = self.lock();
            let core = &view.record.core;
            let observed = locked.applied_observation(
                core.state_sequence,
                core.quiet,
                &core.state,
                &view.state_origin,
                view.state_cause,
            );
            observed.map(|observed| observed.log_line(&locked.label))
        };
        if let Some(line) = line {
            self.log(line);
        }
    }

    pub async fn trace_snapshot(self: &Arc<Self>) -> Vec<Observation> {
        let locked = self.lock();
        locked
            .trace
            .as_ref()
            .map(Ring::snapshot)
            .unwrap_or_default()
    }

    pub fn trace_change(self: &Arc<Self>, change: &Change, outcome: Outcome, reason: &str) {
        self.trace(change_observation(change, outcome, reason));
    }
}

impl Locked<'_> {
    pub(crate) fn applied_observation(
        &mut self,
        sequence: u64,
        quiet: bool,
        state: &SessionState,
        origin: &Origin,
        cause: CauseName,
    ) -> Option<Observation> {
        if sequence <= self.applied_state {
            return None;
        }
        self.applied_state = sequence;
        if quiet {
            return None;
        }
        let source = match origin.source.as_str() {
            "" => cause,
            source => source,
        };
        let observed = Observation {
            source: source.into(),
            claim: state.as_str().to_owned(),
            detail: origin.detail.clone(),
            cause: cause.into(),
            outcome: Outcome::Applied,
            observed_at: origin.observed_at,
            ..Observation::default()
        };
        let observed = stamped(observed, self.wall());
        self.record(observed.clone());
        Some(observed)
    }

    fn record(&mut self, observed: Observation) {
        let trace = self
            .trace
            .get_or_insert_with(|| Ring::new(DEFAULT_CAPACITY));
        trace.record(observed);
    }
}
