use attn_adapters::builtinfacts;
use attn_harness::harness::{Kind, Lifetime};

use crate::daemon::Daemon;

impl Daemon {
    pub async fn lifetime(&self, id: &str) -> Lifetime {
        let (agent, kind, lifetime) = self.store.session_lifetime(id).await;
        let facts = Kind::read(&kind).and_then(|kind| builtinfacts::adapter(&agent, kind));
        let served = facts.is_some_and(|facts| facts.server_terminal.is_some());
        if lifetime == Lifetime::InServer && !served && kind != Kind::Chat.as_str() {
            return Lifetime::InTerminal;
        }
        lifetime
    }

    pub async fn server_conversation(&self, id: &str) -> String {
        if self.lifetime(id).await != Lifetime::InServer {
            return String::new();
        }
        self.store.session_conversation(id).await.native_id
    }

    /// Whether the session runs on in its harness's server and shows nowhere.
    pub async fn hidden(&self, id: &str) -> bool {
        if !self.terminals.of(id).is_empty() {
            return false;
        }
        if let Ok(Some(_)) = self.store.session_placement(id).await {
            return false;
        }
        self.store.session(id).await.is_some() && !self.server_conversation(id).await.is_empty()
    }
}
