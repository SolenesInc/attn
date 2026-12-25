use attn_store::{Ask, StoreError};

use crate::daemon::Daemon;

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
