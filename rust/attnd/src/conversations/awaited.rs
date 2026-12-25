use std::sync::Arc;

use attn_harness::harness::{Availability, ConversationRef};
use attn_protocol::{
    AgentCloseResult, Command, ConversationReadinessResult, Session, SessionLedgerEntry,
    VentTranscript,
};
use attn_rt::golang::quote;
use attn_rt::{BoxFuture, CancelCtx};
use serde::Serialize;
use serde_json::Value;

use crate::garden::{CloseSelf, NoAnswer};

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

    /// Tells the home what happened here. Only at the home does it arrive yet.
    pub async fn enqueue_home_report<M>(self: &Arc<Self>, report: M)
    where
        M: Command + Serialize + Send + 'static,
    {
        let told = self
            .call::<M, Value>(&CancelCtx::background(), report)
            .await;
        if let Err(err) = told {
            self.logf(&format!("home report {}: {err}", M::CMD));
        }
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

    /// Whether the agent of a session can compact. No agent runs here yet.
    pub async fn can_compact(&self, _session: &str) -> bool {
        false
    }

    /// Closes the session that asks for it. The future ends its process, once the caller has its answer.
    pub async fn begin_agent_close(
        &self,
        _close: CloseSelf,
    ) -> std::result::Result<(AgentCloseResult, Option<BoxFuture<()>>), String> {
        Err("sessions cannot be closed yet".into())
    }

    /// Go's resumableInItsSession.
    pub async fn resumable_in_its_session(&self, _of: ConversationRef) -> Availability {
        Availability {
            reason: "conversations cannot be checked yet".into(),
            check_failed: true,
            ..Availability::default()
        }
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
