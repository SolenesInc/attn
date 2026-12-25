use attn_foundation::setting;
use attn_store::{Ask, StoreError};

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

/// Open asks. None is kept yet.
impl Daemon {
    pub async fn open_unanswered_asks_held_by(&self, _: &str) -> Result<Vec<Ask>, StoreError> {
        Ok(Vec::new())
    }

    pub async fn has_unanswered_asks(&self, session: &str) -> bool {
        let asks = self.open_unanswered_asks_held_by(session).await;
        asks.is_ok_and(|asks| !asks.is_empty())
    }
}

impl Daemon {
    /// Tells of the asks that closed with their session, and forgets their pictures.
    pub async fn announce_closed_asks(&self, ids: &[String]) {
        if !ids.is_empty() {
            self.announce_committed().await;
        }
    }
}
