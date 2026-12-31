use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::moment;
use attn_harness::runtime::StandingVerdict;
use attn_harness::sessionstate::{Reason, STATE_RECOVERABLE};
use attn_machine::statetrace::Outcome;
use attn_protocol::go_values::{STATE_IDLE, STATE_LAUNCHING, STATE_WAITING_INPUT, STATE_WORKING};
use serde::{Deserialize, Serialize};

use crate::registry::{Locked, Monitor};
use crate::runs::{Run, RunStop};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    LiveSignal,
    ResolverObservation(Reason),
    LinkTurn(LinkTurn),
    StartupRecovery,
    /// A compaction that a harness owning the session's state reports while no run is open.
    LinkCompaction,
    /// Whether an agent started for a run of the resting bot's routine, in a chat that is not the bot's own.
    RoutineStart,
    RuntimeLost,
    PluginDriverSilent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkTurn {
    pub run: String,
    pub seq: u64,
    /// The run that ended said nothing to the person, so its stop opens no turn.
    pub silent: bool,
    /// The kind of the failure that the run ended with, or empty.
    pub failure: String,
}

#[derive(Clone, Debug)]
pub struct Change {
    pub state: String,
    pub cause: Cause,
    pub request_started_at: Option<SystemTime>,
    pub origin: Origin,
    pub judged_through: Option<SystemTime>,
}

impl Change {
    pub fn new(state: impl Into<String>, cause: Cause) -> Change {
        Change {
            state: state.into(),
            cause,
            request_started_at: None,
            origin: Origin::default(),
            judged_through: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub touch: bool,
    pub broadcast: bool,
}

impl Cause {
    pub fn effects(&self) -> Effects {
        let (touch, broadcast) = match self {
            Cause::LiveSignal | Cause::LinkTurn(_) | Cause::RoutineStart => (true, true),
            Cause::ResolverObservation(_)
            | Cause::LinkCompaction
            | Cause::RuntimeLost
            | Cause::PluginDriverSilent => (false, true),
            Cause::StartupRecovery => (false, false),
        };
        Effects { touch, broadcast }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Cause::LiveSignal => "live_signal",
            Cause::ResolverObservation(_) => "resolver_observation",
            Cause::LinkTurn(_) => "link_turn",
            Cause::LinkCompaction => "link_compaction",
            Cause::RoutineStart => "routine_start",
            Cause::StartupRecovery => "startup_recovery",
            Cause::RuntimeLost => "runtime_lost",
            Cause::PluginDriverSilent => "plugin_driver_silent",
        }
    }

    /// The name of a cause that another machine sent. Empty for one that this build does not know.
    pub(crate) fn named(name: &str) -> &'static str {
        let known = [
            Cause::LiveSignal,
            Cause::ResolverObservation(Reason::ProcessExited),
            Cause::LinkTurn(LinkTurn::default()),
            Cause::LinkCompaction,
            Cause::RoutineStart,
            Cause::StartupRecovery,
            Cause::RuntimeLost,
            Cause::PluginDriverSilent,
        ];
        let mut names = known.iter().map(Cause::name);
        names.find(|known| *known == name).unwrap_or_default()
    }

    pub fn resolved(&self) -> bool {
        matches!(self, Cause::ResolverObservation(_))
    }
}

/// What a batch of changes ended.
#[derive(Default)]
struct Ended {
    snooze: Option<SystemTime>,
    runs: Vec<Run>,
}

impl Monitor {
    pub async fn apply_state(self: &Arc<Self>, change: Change) -> bool {
        self.apply_states(vec![change]).await
    }

    pub(crate) async fn apply_states(self: &Arc<Self>, changes: Vec<Change>) -> bool {
        let Some(last) = changes.last() else {
            return false;
        };
        let mut ended = Ended::default();
        let mut passed_through = Vec::new();
        let view = {
            let mut locked = self.lock();
            let mut accepted = false;
            for (i, change) in changes.iter().enumerate() {
                if !locked.apply_state(change, &mut ended) {
                    continue;
                }
                accepted = true;
                if i < changes.len() - 1 {
                    let state = locked.state.clone();
                    passed_through.extend(locked.applied_observation(
                        state.sequence,
                        state.quiet,
                        &state.state,
                        &state.origin,
                        state.cause,
                    ));
                }
            }
            accepted.then(|| locked.view())
        };
        for observed in passed_through {
            self.log(observed.log_line(&self.label()));
        }
        self.report_runs(ended.runs).await;
        let reason = view
            .as_ref()
            .map(|view| view.record.core.state_reason.clone());
        let applied = match view {
            Some(view) => self.publish(view).await,
            None => false,
        };
        if !applied {
            self.log(format!(
                "state update discarded: session={} state={} cause={}",
                self.label(),
                last.state,
                last.cause.name()
            ));
            self.trace_change(last, Outcome::Discarded, "store_rejected");
            return false;
        }
        let host = &self.registry.host;
        if let Some(deadline) = ended.snooze
            && host.debug()
        {
            let cause = match deadline > host.clock().now() {
                true => "broken",
                false => "expired",
            };
            self.log(format!(
                "snooze {cause}: session={} state={} reason={}",
                self.label(),
                last.state,
                reason.unwrap_or_default()
            ));
        }
        true
    }
}

impl Locked<'_> {
    fn takes_routine_start(&self, state: &str) -> bool {
        let rests = [
            (STATE_IDLE, STATE_WAITING_INPUT),
            (STATE_WAITING_INPUT, STATE_IDLE),
        ];
        self.policy.bot && rests.contains(&(self.state.state.as_str(), state))
    }

    fn apply_state(&mut self, change: &Change, ended: &mut Ended) -> bool {
        let previous = self.state.state.clone();
        match &change.cause {
            Cause::ResolverObservation(reason) => self.reason = reason.to_string(),
            Cause::LinkCompaction => return self.compaction_state(change),
            Cause::RoutineStart if !self.takes_routine_start(&change.state) => return false,
            _ => {}
        }
        let prior_since = self.state.since;
        let prior_failure = self.state.failure.clone();
        let now = self.wall();
        if !self.change_state(&change.state, &change.cause, change.request_started_at, now) {
            return false;
        }
        if change.state == STATE_RECOVERABLE {
            let mut standing = self.standing_verdict();
            if StandingVerdict::preserve_waiting(
                &mut standing,
                &previous,
                prior_since,
                &prior_failure,
            ) {
                self.evidence.standing_verdict = standing;
            }
        }
        let linked = matches!(change.cause, Cause::LinkTurn(_));
        if linked && self.state.state == STATE_WORKING {
            let owed = std::mem::take(&mut self.evidence.initial_prompt_owed);
            self.initial_prompt_taken(owed);
        }
        let mut already_applied = false;
        let state_since = self.state.since;
        let mut restored_since = None;
        if change.cause == Cause::ResolverObservation(Reason::ClassifierVerdict)
            && let Some(verdict) = self.evidence.standing_verdict.as_mut()
        {
            if verdict.turn_applied
                && matches!(previous.as_str(), STATE_LAUNCHING | STATE_RECOVERABLE)
            {
                already_applied = true;
                restored_since = verdict.applied_at.or(Some(verdict.observed_at));
            } else {
                verdict.record_applied(state_since, true);
            }
        }
        if let Some(since) = restored_since {
            self.state.since = Some(since);
        }
        self.state.origin = change.origin.clone();
        self.state.cause = change.cause.name();
        if change.cause.effects().touch {
            self.touched_at = Some(self.wall());
        }
        let deadline = self.turn.snoozed_until;
        let quiet =
            self.state.silent || self.policy.quiet_notifications && self.notification_stop();
        let quiet_stop = self.evidence.idle_compaction || quiet;
        let now = self.wall();
        let rests_as_before = already_applied || self.bot_rests_without_run(&previous);
        let opened_turn = !rests_as_before && self.open_turn(now, quiet_stop);
        if deadline.is_some() && self.turn.snoozed_until.is_none() {
            ended.snooze = deadline;
        }
        self.sync_auto_settle();
        let stop = RunStop { opened_turn, quiet };
        let now = self.wall();
        let runs = self.observe_run(&previous, &change.cause, stop, now);
        ended.runs.extend(runs);
        self.judged.apply(change.judged_through);
        true
    }
}
