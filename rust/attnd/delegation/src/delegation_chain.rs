use std::collections::HashSet;

use attn_documents::bot::Bot;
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

    /// The bot whose worker the session is: the nearest bot above it in its delegation chain.
    pub async fn bot_of_worker(&self, session: &str) -> Option<Bot> {
        let chain = self.dispatches().await.chain(session);
        if chain.is_empty() || self.bot_of_session(session).await.is_some() {
            return None;
        }
        for above in chain {
            if let Some(bot) = self.bot_of_session(&above).await {
                let own = self.store.for_profile(&bot.profile_id);
                return own.session_ledger_entry(session).await.map(|_| bot);
            }
        }
        None
    }
}
