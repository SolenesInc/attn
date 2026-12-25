use std::sync::Arc;

use attn_machine::statetrace::Outcome;
use attn_session_monitor::{Change, change_observation};

use crate::daemon::Daemon;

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
}
