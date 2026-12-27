use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn can_compact(&self, session: &str) -> bool {
        self.conversation(session).await.can_compact().await.is_ok()
    }
}
