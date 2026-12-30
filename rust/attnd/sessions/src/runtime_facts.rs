//! What a fact about a session's state carries, so that a client is told what was true when it happened.

use attn_harness::runtime::RuntimeCore;
use attn_rt::bus::Event;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_STATE_CHANGED;
use attnd_base::sessions::runtime_facts::{RuntimeFactPayload, session_runtime_fact};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn session_state_changed_event(&self, session: &str) -> Event {
        match self.session_runtime_view(session).await {
            Some(view) => session_runtime_fact(SESSION_STATE_CHANGED, session, view.core(), None),
            None => Event::new(SESSION_STATE_CHANGED, session),
        }
    }

    pub async fn broadcast_session_state_changed(&self, session: &str) {
        let changed = self.session_state_changed_event(session).await;
        #[expect(
            clippy::disallowed_methods,
            reason = "the payload is read from the session after the write"
        )]
        self.publish_facts(vec![changed]).await;
    }

    /// The runtime core that a fact of a session carries.
    pub fn carried_core(&self, event: &Event) -> Option<RuntimeCore> {
        let carried: Result<RuntimeFactPayload, _> = event.decode();
        carried.ok().and_then(|carried| carried.core)
    }
}
