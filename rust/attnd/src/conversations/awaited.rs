use crate::daemon::Daemon;

impl Daemon {
    pub async fn can_compact(&self, session: &str) -> bool {
        self.conversation(session).await.can_compact().await.is_ok()
    }
}
