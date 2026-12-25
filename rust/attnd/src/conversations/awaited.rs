use attn_harness::harness::Choice;
use attn_protocol::Session;
use attn_rt::golang::quote;

use crate::daemon::Daemon;
use crate::sessions::NotOneSession;

impl Daemon {
    /// The open session that the words name for a caller of the profile. A member who is in no session is not found, where
    /// Go tells a caller that asks to peek that the member sleeps.
    pub async fn agent_peek_target(
        &self,
        profile: &str,
        named: &str,
    ) -> Result<Session, NotOneSession> {
        let named = named.trim();
        if named.is_empty() {
            return Err(NotOneSession::NotFound);
        }
        if let Some(session) = self.store.session(named).await {
            return Ok(session);
        }
        let member = self.crew_member_in(profile, named).await.map_err(|err| {
            self.logf(&format!(
                "agent peek crew resolution: target={} err={err}",
                quote(named)
            ));
            NotOneSession::NotFound
        })?;
        if let Some(member) = member {
            let session = self.store.session(&member.binding_session).await;
            return session.ok_or(NotOneSession::NotFound);
        }
        let found = match self.resolve_live_session(named, "").await {
            Err(NotOneSession::NotFound) => self.live_session_named(named, profile).await,
            found => found,
        };
        let session = self.store.session(&found?.id).await;
        session.ok_or(NotOneSession::NotFound)
    }

    pub async fn can_compact(&self, session: &str) -> bool {
        self.conversation(session).await.can_compact().await.is_ok()
    }

    /// Starts the agent that a chat switched to. No chat runs yet.
    pub async fn chat_left(&self, _session: &str, _to: Choice) {}

    /// The chats whose log holds the conversation. No chat is open yet.
    pub async fn chats_holding(&self, _conversation: &str) -> Vec<String> {
        Vec::new()
    }
}
