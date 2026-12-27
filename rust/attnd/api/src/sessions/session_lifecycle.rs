use attn_session_monitor::session_lifecycle::*;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn lock_session_lifecycles<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> Vec<SessionLease> {
        self.sessions.lifecycles().lock_many(ids).await
    }
}
