use std::sync::Arc;

use crate::daemon::Daemon;

impl Daemon {
    /// Gives the turn back to the agent after the user answered it, unless the session still asks something.
    pub async fn hand_back_turn(self: &Arc<Self>, session: &str) {
        if session.is_empty() || self.has_unanswered_asks(session).await {
            return;
        }
        let handed = self.monitor_command(session, "hand_back", None, "").await;
        if let Err(err) = handed {
            self.logf(&format!("hand back turn: {err}"));
        }
    }
}
