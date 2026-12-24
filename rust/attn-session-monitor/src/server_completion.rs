use std::sync::Arc;

use crate::registry::Monitor;

#[derive(Clone, Debug, Default)]
pub(crate) struct ServerCompletions {
    pub observed: i64,
    pub applied: i64,
}

impl ServerCompletions {
    pub fn apply(&mut self, completion: i64) -> bool {
        let applies = completion > self.applied;
        self.applied = self.applied.max(completion);
        applies
    }

    pub fn restore(&mut self, completion: i64) {
        self.observed = self.observed.max(completion);
        self.applied = self.applied.max(completion);
    }
}

impl Monitor {
    pub fn record_server_completion(self: &Arc<Self>, completion: i64) {
        let mut locked = self.lock();
        if completion > locked.completions.observed {
            locked.completions.observed = completion;
            locked.resolve_soon();
        }
    }

    pub fn observed_server_completion(self: &Arc<Self>) -> i64 {
        self.lock().completions.observed
    }

    pub(crate) fn ends_unseen_server_run(self: &Arc<Self>, completion: i64) -> bool {
        completion > self.lock().completions.applied
    }
}
