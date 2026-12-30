use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::harness::UnjudgedReplies;
use attn_protocol::go_values::{STATE_IDLE, STATE_UNKNOWN, STATE_WAITING_INPUT};
use attn_rt::golang::zero_time;

use crate::registry::Monitor;

#[derive(Clone, Debug, Default)]
pub(crate) struct JudgedReplies {
    pub observed: Option<SystemTime>,
    pub applied: Option<SystemTime>,
    pub watched_since: Option<SystemTime>,
}

impl JudgedReplies {
    pub fn through(
        through: Option<SystemTime>,
        watched_since: Option<SystemTime>,
    ) -> JudgedReplies {
        JudgedReplies {
            observed: through,
            applied: through,
            watched_since,
        }
    }

    pub fn observe(&mut self, through: Option<SystemTime>) {
        self.observed = self.observed.max(through);
    }

    pub fn waits_to_apply(&self) -> bool {
        self.observed > self.applied
    }

    pub fn apply(&mut self, through: Option<SystemTime>) -> bool {
        let applies = through > self.applied;
        self.applied = self.applied.max(through);
        applies
    }
}

impl Monitor {
    pub(crate) fn unjudged_replies(self: &Arc<Self>) -> UnjudgedReplies {
        let locked = self.lock();
        UnjudgedReplies {
            after: locked.judged.observed.unwrap_or_else(zero_time),
            before: locked.judged.watched_since.unwrap_or_else(zero_time),
        }
    }
}

pub(crate) fn settled_state(state: &str) -> bool {
    [STATE_IDLE, STATE_WAITING_INPUT, STATE_UNKNOWN].contains(&state)
}
