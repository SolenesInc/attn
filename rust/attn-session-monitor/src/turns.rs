use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::crashpoint;
use attn_harness::{Error, attention};
use attn_machine::statetrace::{Observation, Outcome};
use attn_protocol::SessionState;
use attn_rt::golang::{rfc3339_nano, zero_time};

use crate::commands::{Command, CommandKind};
use crate::registry::{Locked, Monitor};
use crate::view::Key;
use attn_harness::runtime::Settler;

pub const SNOOZE_WAKE_TIMER: &str = "monitorSnoozeWake";

const ROUTINE_HAS_NO_TURN: &str = "a routine chat opens no turn; its result goes to the bot's chat";

/// What an agent asks of its own turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTurnAction {
    Open,
    Settle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTurnOutcome {
    NotOpen,
    Opened,
    OpensAtStop,
    Settled,
    Snoozed,
    Withdrawn,
}

impl AgentTurnOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentTurnOutcome::NotOpen => "not_open",
            AgentTurnOutcome::Opened => "opened",
            AgentTurnOutcome::OpensAtStop => "opens_at_stop",
            AgentTurnOutcome::Settled => "settled",
            AgentTurnOutcome::Snoozed => "snoozed",
            AgentTurnOutcome::Withdrawn => "withdrawn",
        }
    }
}

pub(crate) fn stamp(at: Option<SystemTime>) -> String {
    rfc3339_nano(at.unwrap_or_else(zero_time))
}

impl Locked<'_> {
    pub(crate) fn open_turn(&mut self, now: SystemTime, quiet_stop: bool) -> bool {
        let state = &self.state.state;
        let requested = self.turn.requested_at.is_some();
        let never = self.policy.routine || self.policy.worker && !requested;
        if never || !attention::opens_turn(state) {
            return false;
        }
        if quiet_stop && !requested && !attention::opens_turn_after_notification(state) {
            return false;
        }
        if self.turn.snoozed_until.is_some() {
            if self.snoozed() && !attention::breaks_snooze(state, &self.reason) {
                return false;
            }
            self.turn.snoozed_until = None;
            self.wake_timer = None;
        }
        let opened = !self.turn_owed();
        if opened {
            self.turn.opened_at = Some(now);
        }
        self.grant_turn_request();
        opened
    }

    pub(crate) fn mark_capture_reply(&mut self) {
        if self.turn_owed() {
            self.turn.capture_at = self.turn.opened_at;
        }
    }

    pub(crate) fn quiet_notification_run(&self) -> bool {
        let turn = &self.turn;
        self.input.in_notification_run()
            && !attention::capture_reply_owed(turn.opened_at, turn.settled_at, turn.capture_at)
    }

    pub(crate) fn notification_stop(&self) -> bool {
        self.input.stop_follows_notification() && !attention::run_failed(&self.reason)
    }

    fn grant_turn_request(&mut self) {
        if self.turn.requested_at.is_some() && self.turn_owed() {
            self.turn.agent_at = self.turn.opened_at;
            self.turn.requested_at = None;
        }
    }

    pub(crate) fn bot_rests_without_run(&self, previous: &SessionState) -> bool {
        self.policy.bot
            && self.state.state == SessionState::Idle
            && *previous != SessionState::Working
    }

    pub(crate) fn turn_owed(&self) -> bool {
        self.turn.opened_at > self.turn.settled_at
    }

    pub(crate) fn turn_by_agent(&self) -> bool {
        let turn = &self.turn;
        attention::turn_by_agent(turn.opened_at, turn.settled_at, turn.agent_at)
    }

    pub(crate) fn settle_for_agent(&mut self, now: SystemTime, by: Settler) {
        self.turn.settled_at = Some(now);
        self.turn.settled_by = Some(by);
        self.turn.agent_at = Some(now);
        self.auto_settle = None;
    }

    fn agent_turn(
        &mut self,
        action: AgentTurnAction,
        now: SystemTime,
    ) -> Result<AgentTurnOutcome, Error> {
        if action == AgentTurnAction::Settle {
            let withdrawn = self.turn.requested_at.take().is_some();
            self.run_asked_for_turn(false);
            if self.turn_owed() {
                if !self.turn_by_agent() {
                    return Err("this turn opened when you stopped, not with attn turn open; only the user settles it".into());
                }
                self.settle_for_agent(now, Settler::Agent);
                return Ok(AgentTurnOutcome::Settled);
            }
            return Ok(match withdrawn {
                true => AgentTurnOutcome::Withdrawn,
                false => AgentTurnOutcome::NotOpen,
            });
        }
        if self.policy.routine {
            return Err(ROUTINE_HAS_NO_TURN.into());
        }
        self.turn.requested_at = Some(now);
        self.run_asked_for_turn(true);
        if self.snoozed() {
            return Ok(AgentTurnOutcome::Snoozed);
        }
        if !self.turn_owed() {
            if self.state.state == SessionState::Working {
                return Ok(AgentTurnOutcome::OpensAtStop);
            }
            self.turn.opened_at = Some(now);
        }
        self.grant_turn_request();
        Ok(AgentTurnOutcome::Opened)
    }

    pub(crate) fn settle(&mut self, turn: Option<SystemTime>, now: SystemTime) -> bool {
        if self.turn.opened_at != turn {
            return false;
        }
        self.turn.settled_at = Some(now);
        self.turn.settled_by = Some(Settler::User);
        self.auto_settle = None;
        true
    }

    pub(crate) fn snooze(
        &mut self,
        turn: Option<SystemTime>,
        until: Option<SystemTime>,
        now: SystemTime,
    ) -> bool {
        if !self.settle(turn, now) {
            return false;
        }
        self.turn.snoozed_until = until;
        self.arm_wake();
        true
    }

    pub(crate) fn snoozed(&self) -> bool {
        self.turn.snoozed_until > Some(self.now())
    }

    pub(crate) fn arm_wake(&mut self) {
        self.wake_timer = None;
        let Some(deadline) = self.turn.snoozed_until else {
            return;
        };
        let (monitor, key) = (self.monitor.clone(), self.key());
        let after = deadline.duration_since(self.now()).unwrap_or_default();
        let host = self.host();
        let timer = host
            .life()
            .after_func(host.clock(), SNOOZE_WAKE_TIMER, after, move || {
                Box::pin(async move { monitor.wake_at_deadline(key, deadline).await })
            });
        self.wake_timer = Some(timer);
    }

    pub(crate) fn wake(&mut self, deadline: Option<SystemTime>, at: SystemTime) -> bool {
        if deadline.is_none() || self.turn.snoozed_until != deadline {
            return false;
        }
        self.turn.snoozed_until = None;
        self.wake_timer = None;
        if attention::opens_turn(&self.state.state) && !self.turn_owed() {
            let later = Some(at) > self.turn.settled_at;
            self.turn.opened_at = Some(if later { at } else { self.wall() });
        }
        self.grant_turn_request();
        true
    }

    fn surface_turn(&mut self, now: SystemTime) -> Result<(), Error> {
        let state = &self.state.state;
        if self.policy.routine {
            return Err(ROUTINE_HAS_NO_TURN.into());
        }
        if self.turn_owed() && !self.policy.bot {
            let opened = stamp(self.turn.opened_at);
            return Err(format!("a turn is already owed: it opened at {opened}").into());
        }
        if self.snoozed() {
            let until = stamp(self.turn.snoozed_until);
            return Err(format!("the user snoozed the agent until {until}").into());
        }
        if !attention::opens_turn(state) && *state != SessionState::Working {
            return Err(format!("the agent is {state}").into());
        }
        self.turn.opened_at = Some(now);
        Ok(())
    }
}

impl Monitor {
    pub async fn open_failed_launch_turn(self: &Arc<Self>, now: SystemTime) {
        let view = {
            let mut locked = self.lock();
            if locked.policy.routine || locked.policy.worker || locked.turn_owed() {
                return;
            }
            locked.turn.opened_at = Some(now);
            locked.view()
        };
        self.publish(view).await;
    }

    pub async fn settle_failed_launch_turn(self: &Arc<Self>, now: SystemTime) {
        let view = {
            let mut locked = self.lock();
            let opened = locked.turn.opened_at;
            if !locked.turn_owed() || !locked.settle(opened, now) {
                return;
            }
            locked.view()
        };
        self.publish(view).await;
    }

    pub(crate) async fn wake_at_deadline(self: &Arc<Self>, key: Key, deadline: SystemTime) {
        crashpoint::at("snooze-wake-running").await;
        let wake = Command {
            key,
            kind: CommandKind::Wake,
            turn: None,
            until: Some(deadline),
        };
        if let Ok(view) = self.decide(wake, deadline)
            && self.publish(view).await
        {
            self.trace_wake("deadline");
        }
    }

    pub fn stop_wake(self: &Arc<Self>) {
        self.lock().wake_timer = None;
    }

    pub async fn agent_turn(
        self: &Arc<Self>,
        action: AgentTurnAction,
        now: SystemTime,
    ) -> Result<AgentTurnOutcome, Error> {
        let (outcome, view) = {
            let mut locked = self.lock();
            (locked.agent_turn(action, now), locked.view())
        };
        self.publish(view).await;
        outcome
    }

    /// When the turn opened.
    pub async fn surface(self: &Arc<Self>, now: SystemTime) -> Result<SystemTime, Error> {
        let view = {
            let mut locked = self.lock();
            locked.surface_turn(now)?;
            locked.view()
        };
        let state = view.record.core.state.as_str().to_owned();
        self.publish(view).await;
        self.trace(Observation {
            source: "supervisor".into(),
            claim: state,
            cause: "surface".into(),
            outcome: Outcome::Applied,
            ..Observation::default()
        });
        Ok(now)
    }

    pub(crate) fn trace_wake(self: &Arc<Self>, cause: &str) {
        let (state, label) = {
            let locked = self.lock();
            (locked.state.state.as_str().to_owned(), locked.label.clone())
        };
        if self.registry.host.debug() {
            self.log(format!("snooze woken: session={label} cause={cause}"));
        }
        self.trace(Observation {
            source: "user".into(),
            claim: state,
            detail: cause.into(),
            cause: "wake".into(),
            outcome: Outcome::Applied,
            ..Observation::default()
        });
    }
}
