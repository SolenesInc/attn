use super::Chat;

impl Chat {
    pub async fn shows(&self) -> String {
        self.host().sessions().bot_chat_shows(&self.id).await
    }

    pub async fn instructions_version(&self, shows: &str) -> i64 {
        let sessions = self.host().sessions();
        sessions.instructions_version(&self.id, shows).await
    }
}
