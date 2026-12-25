use std::sync::Arc;

use attn_session_monitor::Change;

use crate::daemon::Daemon;

impl Daemon {
    pub async fn apply_state(self: &Arc<Self>, session: &str, change: Change) -> bool {
        if let Some(monitor) = self.monitors.of(session) {
            return monitor.apply_state(change).await;
        }
        self.logf(&format!(
            "state update discarded: session={session} state={}: no monitor runs it",
            change.state
        ));
        self.record_unwatched_state(session, &change).await;
        false
    }
}
