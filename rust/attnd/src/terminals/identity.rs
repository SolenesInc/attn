use attn_foundation::protocol::SESSION_KIND_CHAT;
use attn_harness::harness::chat_of_anchor;

use crate::daemon::Daemon;

impl Daemon {
    pub async fn session_in_terminal(&self, terminal: &str) -> String {
        self.terminal_identity(terminal).await.0
    }

    /// The session that speaks from a terminal, and its profile. A chat and a conversation on a harness's server have no
    /// terminal of their own, but a name that stands in for one.
    pub async fn terminal_identity(&self, terminal: &str) -> (String, String) {
        if let Some(caller) = self.resolve_caller(terminal).await {
            let profile = match caller.profile.is_empty() {
                true => self.session_profile_owner(&caller.session).await,
                false => caller.profile,
            };
            return (caller.session, profile);
        }
        let terminal = terminal.trim();
        let session = match chat_of_anchor(terminal) {
            Some(chat) => {
                let named = self.store.session(&chat).await;
                match named.is_some_and(|session| session.kind == SESSION_KIND_CHAT) {
                    true => chat,
                    false => String::new(),
                }
            }
            None => self.terminals.showing(terminal).unwrap_or_default(),
        };
        let profile = self.session_profile_owner(&session).await;
        (session, profile)
    }
}
