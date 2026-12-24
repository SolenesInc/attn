use std::sync::Arc;
use std::time::Duration;

use crate::registry::Monitor;

impl Monitor {
    pub(crate) fn begin_classifying_turn(self: &Arc<Self>, turn: &str) -> bool {
        let mut locked = self.lock();
        if locked.classified_turn == turn || locked.classifying_turn == turn {
            return false;
        }
        locked.classifying_turn = turn.into();
        true
    }

    pub fn mark_forced_stop(self: &Arc<Self>) {
        let mut locked = self.lock();
        locked.forced_stop = Some(locked.wall());
    }

    pub fn consume_forced_stop(self: &Arc<Self>) -> bool {
        let mut locked = self.lock();
        let Some(at) = locked.forced_stop.take() else {
            return false;
        };
        let passed = locked.wall().duration_since(at).unwrap_or_default();
        passed <= FORCED_STOP_SUPPRESS_TTL
    }

    pub fn clear_forced_stop(self: &Arc<Self>) {
        self.lock().forced_stop = None;
    }
}

const FORCED_STOP_SUPPRESS_TTL: Duration = Duration::from_secs(30);
