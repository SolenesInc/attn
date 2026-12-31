use super::Chat;

impl Chat {
    pub async fn is_bots_own(&self) -> bool {
        self.host()
            .sessions()
            .is_bots_own_chat(self.id.as_str())
            .await
    }

    pub async fn instructions_version(&self) -> i64 {
        let sessions = self.host().sessions();
        sessions.instructions_version(self.id.as_str()).await
    }
}
