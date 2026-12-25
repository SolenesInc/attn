//! What a home takes in of an outpost's sessions once their bridge is up.

use std::sync::Arc;

use attn_links::bridge::{Conn, Error};
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

impl Daemon {
    /// Brings the sessions of the outpost in line with what runs there. The home applies no session of another machine yet,
    /// so it leaves them as its store has them.
    pub async fn recover_outpost(&self, _: &CancelCtx, _: &str, _: &Conn) -> Result<(), Error> {
        Ok(())
    }

    /// Looks at the inboxes of the outpost's sessions, whose messages may have waited for its bridge.
    pub async fn kick_outpost_inboxes(self: &Arc<Self>, host: &str) {
        if !self.role.active() {
            return;
        }
        for session in self.store.sessions("").await {
            if session.host.as_deref() == Some(host) {
                self.kick_session_inbox_addresses(session.id);
            }
        }
        self.kick_waiting_tenders_on(host).await;
    }
}
