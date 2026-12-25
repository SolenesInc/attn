use super::Chat;

impl Chat {
    pub async fn instructions_version(&self) -> i64 {
        self.host().sessions().instructions_version(&self.id).await
    }
}
