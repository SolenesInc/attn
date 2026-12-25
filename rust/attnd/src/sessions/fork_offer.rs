//! The offer to open the session that a conversation was forked from, beside the fork.

use std::collections::HashMap;

use attn_protocol::Session;
use parking_lot::Mutex;

use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_REREGISTERED;

#[derive(Default)]
pub struct ForkOffers {
    originals: Mutex<HashMap<String, String>>,
}

impl ForkOffers {
    pub fn offer(&self, fork: &str, original: &str) {
        self.originals.lock().insert(fork.into(), original.into());
    }

    pub fn of(&self, fork: &str) -> Option<String> {
        self.originals.lock().get(fork).cloned()
    }

    /// Whether there was one.
    pub fn end(&self, fork: &str) -> bool {
        self.originals.lock().remove(fork).is_some()
    }
}

impl Daemon {
    pub fn decorate_session_fork_offer(&self, session: &mut Session) {
        session.fork_offer = self.sessions.fork_offers.of(&session.id);
    }

    pub async fn end_fork_offer(&self, fork: &str) {
        if self.sessions.fork_offers.end(fork) {
            self.publish_fact(SESSION_REREGISTERED, fork).await;
        }
    }
}
