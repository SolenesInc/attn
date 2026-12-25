use attn_harness::harness::ConversationRef;
use attn_protocol::{ConversationReadinessResult, Session, SessionLedgerEntry, VentTranscript};
use attn_rt::golang::quote;

use crate::daemon::Daemon;
use crate::garden::NoAnswer;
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

    /// Why the agent of a session cannot compact. No agent runs here yet.
    pub async fn compact_refusal(&self, _session: &str) -> Result<(), String> {
        Err("no agent of this daemon can compact yet".into())
    }

    /// The transcript that a session's agent writes on this machine. No agent runs yet, so none is written.
    pub async fn inspectable_transcript(&self, _: &Session) -> Option<VentTranscript> {
        None
    }

    /// Goes on with a close that waits for the session's compaction. None is begun yet.
    pub async fn kick_compacting_close(&self, _session: &str) {}

    /// Whether the plugin's compaction is the one that a close waits for. None is begun yet.
    pub fn compaction_matches(
        &self,
        _session: &str,
        _input: &str,
        _plugin: &str,
        _run: &str,
        _conversation: &str,
    ) -> bool {
        false
    }

    pub async fn can_compact(&self, session: &str) -> bool {
        self.compact_refusal(session).await.is_ok()
    }

    /// Asks an outpost whether a conversation of a session is still in its harness's storage.
    pub async fn placed_conversation_readiness(
        &self,
        host: &str,
        _conversation: &ConversationRef,
        _entry: &SessionLedgerEntry,
    ) -> std::result::Result<ConversationReadinessResult, NoAnswer> {
        Err(unreachable_now(host))
    }
}

fn unreachable_now(host: &str) -> NoAnswer {
    NoAnswer {
        text: format!("{host} is unreachable; this needs it now"),
        answered: false,
    }
}
