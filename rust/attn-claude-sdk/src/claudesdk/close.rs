use serde::{Deserialize, Serialize};

use super::opt::zero_list;
use super::opt::{Obj, Raw, is_false, is_zero, zero};
use super::{
    Beginning, Effects, Error, INITIALIZE_BUDGET, INITIALIZE_REF, Launch, Message, Resolve,
    SpareState, State,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LifecycleState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub closing: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub aborted: bool,
    #[serde(skip_serializing_if = "StartupClock::is_zero")]
    pub startup: StartupClock,
    #[serde(skip_serializing_if = "SpareState::is_zero")]
    pub spare: SpareState,
}

impl LifecycleState {
    pub(super) fn is_zero(&self) -> bool {
        !self.closing && !self.aborted && self.startup.is_zero() && self.spare.is_zero()
    }
}

/// Starts the startup clock, and parks a prewarmed spare. A spare's budget counts throughout, hook time included
/// (sdk.d.ts 0.3.353, prewarm's initializeTimeoutMs).
pub(super) fn new_lifecycle(launch: &Launch, beginning: &Beginning) -> LifecycleState {
    let mut clock = StartupClock::new(beginning);
    if launch.options.await_claim && clock.due != 0 {
        clock.hook_time = true;
    }
    LifecycleState {
        startup: clock,
        spare: SpareState {
            parked: launch.options.await_claim,
            ..SpareState::default()
        },
        ..LifecycleState::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StartupClock {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub due: i64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub left: i64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub hook_time: bool,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<String>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub mark: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub mark_at: i64,
}

/// The hook events that hold the startup budget and count as startupHooksOpen, each hook_id once
/// (lifecycle/startup-hooks-open-by-event).
const STARTUP_HOOK_EVENTS: [&str; 2] = ["SessionStart", "Setup"];

impl StartupClock {
    fn new(beginning: &Beginning) -> StartupClock {
        if !beginning.startup {
            return StartupClock::default();
        }
        let (budget, hook_time) = match beginning.initialize_timeout {
            Some(budget) => (budget, true),
            None => (INITIALIZE_BUDGET.as_nanos() as i64, false),
        };
        StartupClock {
            due: beginning.at.wrapping_add(budget),
            hook_time,
            ..StartupClock::default()
        }
    }

    fn waiting(&self) -> bool {
        self.due != 0 || self.left != 0
    }

    fn is_zero(&self) -> bool {
        *self == StartupClock::default()
    }
}

impl State {
    pub(super) fn observe_startup(&mut self, m: &Message, at: i64) {
        let clock = &mut self.d.lifecycle.startup;
        if !clock.waiting() {
            return;
        }
        let frame = Obj::lossy(m.raw.get());
        match m.kind().as_str() {
            "keep_alive" => {
                let mark = frame.text("startup_mark");
                if mark.is_empty() {
                    return;
                }
                clock.mark = mark;
                clock.mark_at = at;
            }
            "system/hook_started" => {
                let id = frame.text("hook_id");
                let event = frame.text("hook_event");
                if !STARTUP_HOOK_EVENTS.contains(&event.as_str()) || clock.hooks.contains(&id) {
                    return;
                }
                if clock.hooks.is_empty() && !clock.hook_time {
                    clock.left = clock.due.wrapping_sub(at);
                    clock.due = 0;
                }
                clock.hooks.push(id);
            }
            "system/hook_response" => {
                let id = frame.text("hook_id");
                let Some(i) = clock.hooks.iter().position(|hook| *hook == id) else {
                    return;
                };
                clock.hooks.remove(i);
                if clock.hooks.is_empty() && !clock.hook_time {
                    clock.due = at.wrapping_add(clock.left);
                    clock.left = 0;
                }
            }
            _ => return,
        }
        self.touch();
    }

    pub(super) fn expire_startup(&mut self, at: i64, to: &mut dyn Effects) {
        let clock = &self.d.lifecycle.startup;
        if clock.due == 0 || at < clock.due {
            return;
        }
        let error = Error::InitializeTimeout {
            hooks_open: clock.hooks.len(),
            mark: clock.mark.clone(),
            mark_age_ms: (!clock.mark.is_empty())
                .then(|| clock.due.wrapping_sub(clock.mark_at) / 1_000_000),
        };
        self.stop_startup_clock();
        self.d.calls.retain(|call| call.reference != INITIALIZE_REF);
        to.resolve(Resolve {
            reference: INITIALIZE_REF.to_string(),
            result: Err(error),
        });
    }

    pub(super) fn stop_startup_clock(&mut self) {
        if self.d.lifecycle.startup.waiting() {
            self.d.lifecycle.startup = StartupClock::default();
            self.touch();
        }
    }

    pub(super) fn close(&mut self, to: &mut dyn Effects) {
        self.d.lifecycle.closing = true;
        self.touch();
        self.spare_closed(to);
        self.spare_ended(Error::Closed, to);
        self.close_calls(to);
        self.close_input(to);
    }

    /// Rejects each waiting call at the close, so an answer the CLI still writes reaches no one
    /// (lifecycle/close-with-open-call).
    pub(super) fn close_calls(&mut self, to: &mut dyn Effects) {
        self.stop_startup_clock();
        for call in std::mem::take(&mut self.d.calls) {
            to.resolve(Resolve {
                reference: call.reference,
                result: Err(Error::Closed),
            });
        }
    }

    /// Rejects at once a call that began after the close (lifecycle/call-after-close).
    pub(super) fn reject_after_close(&mut self, to: &mut dyn Effects) {
        if self.d.lifecycle.closing {
            self.close_calls(to);
        }
    }

    pub(super) fn abort(&mut self, to: &mut dyn Effects) {
        self.d.lifecycle.aborted = true;
        self.touch();
        self.close_input(to);
    }
}

/// The SDK's abort controller option. A caller aborts by cancelling the context it gives the query driver.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AbortController;

pub(super) fn call_close(
    _s: &mut State,
    _reference: &str,
    _args: &[Raw],
    _to: &mut dyn Effects,
) -> Result<(), Error> {
    Err(Error::NotPorted)
}

pub(super) fn result_close(_response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    Err(Error::NotPorted)
}
