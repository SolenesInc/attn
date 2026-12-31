use attn_harness::harness::chat_of_anchor;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The session that a terminal, a caller or a chat's anchor stands for. Empty when there is none.
    pub async fn session_in_terminal(&self, terminal: &str) -> String {
        self.terminal_identity(terminal).await.0
    }

    /// The session and its profile.
    pub async fn terminal_identity(&self, terminal: &str) -> (String, String) {
        if let Some(caller) = self.resolve_caller(terminal).await {
            let profile = match caller.profile.is_empty() {
                true => self.session_profile_owner(caller.session.as_str()).await,
                false => caller.profile,
            };
            return (caller.session.into_inner(), profile);
        }
        let terminal = terminal.trim();
        let session = match chat_of_anchor(terminal) {
            Some(session) => {
                let row = self
                    .store
                    .across_profiles("resolves chat session identity from terminal anchor")
                    .session(session.as_str())
                    .await;
                if row.is_none_or(|row| row.kind != attn_protocol::SessionKind::Chat) {
                    return Default::default();
                }
                session.into_inner()
            }
            None => self.terminals.showing(terminal).unwrap_or_default(),
        };
        let profile = self.session_profile_owner(&session).await;
        (session, profile)
    }
}
