use std::collections::HashSet;

use attn_protocol::SessionID;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Whether the caller sent the target's agent, or one above it.
    pub async fn in_delegation_chain(&self, caller: &str, profile: &str, target: &str) -> bool {
        let dispatches = self.dispatches().await;
        let mut seen: HashSet<SessionID> = HashSet::new();
        let mut at = SessionID::from(target);
        while seen.insert(at.clone()) {
            let Some(above) = dispatches.dispatchers.get(&at) else {
                return false;
            };
            let Some(dispatcher) = self.session_of_actor(above).await else {
                return false;
            };
            let ancestor = self.store.session(&dispatcher).await;
            if ancestor.is_none_or(|ancestor| ancestor.profile_id != profile) {
                return false;
            }
            if dispatcher == *caller {
                return true;
            }
            at = dispatcher;
        }
        false
    }
}
