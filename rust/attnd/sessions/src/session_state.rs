use std::sync::Arc;

use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_machine::statetrace::Outcome;
use attn_session_monitor::{Cause, Change, change_observation};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn apply_state(self: &Arc<Self>, session: &str, change: Change) -> bool {
        if let Some(monitor) = self.session_monitor(session) {
            return monitor.apply_state(change).await;
        }
        self.logf(&format!(
            "state update discarded: session={session} state={}: no monitor runs it",
            change.state
        ));
        let discarded = change_observation(&change, Outcome::Discarded, "no_monitor");
        self.record_state_observation(session, discarded);
        false
    }

    /// Marks a session of this machine whose terminal is gone as one that can start again.
    pub async fn lose_runtime(self: &Arc<Self>, session: &str, cause: Cause) {
        if let Some(monitor) = self.session_monitor(session) {
            monitor.keep_open_question().await;
        }
        self.apply_state(session, Change::new(STATE_RECOVERABLE, cause))
            .await;
        self.mark_session_recoverable(session).await;
    }
}
