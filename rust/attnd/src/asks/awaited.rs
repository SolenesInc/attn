use attn_foundation::setting;

use crate::daemon::Daemon;

impl Daemon {
    /// Whether the session's agent was told of asks as it started.
    pub async fn launched_with_asks(&self, session: &str) -> bool {
        match self.store.launch_intent(session).await {
            Some(intent) => intent.asks,
            None => self.on(&setting::ASKS_ENABLED),
        }
    }
}
