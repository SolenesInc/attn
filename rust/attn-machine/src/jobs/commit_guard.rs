use std::sync::Arc;

use parking_lot::Mutex;

/// Settles which comes first: a job writing its result down, or its cancellation.
#[derive(Debug, Default)]
pub struct CommitGuard(Mutex<Fence>);

#[derive(Debug, Default)]
struct Fence {
    cancelled: bool,
    committing: bool,
}

/// While it is held, the job is not cancelled.
#[derive(Debug)]
pub struct Committing(Arc<CommitGuard>);

impl CommitGuard {
    /// None once the job is cancelled: it must not write then.
    pub fn enter(self: &Arc<Self>) -> Option<Committing> {
        let mut fence = self.0.lock();
        if fence.cancelled {
            return None;
        }
        fence.committing = true;
        Some(Committing(self.clone()))
    }

    /// Whether the job may be cancelled, which is then settled.
    pub(super) fn try_fence(&self) -> bool {
        let mut fence = self.0.lock();
        if fence.committing {
            return false;
        }
        fence.cancelled = true;
        true
    }
}

impl Drop for Committing {
    fn drop(&mut self) {
        self.0.0.lock().committing = false;
    }
}
