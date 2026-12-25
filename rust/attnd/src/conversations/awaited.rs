use std::sync::Arc;

use attn_machine::jobs::Runner;
use attn_protocol::{Command, Session};
use attn_rt::CancelCtx;
use serde::Serialize;
use serde_json::Value;

use crate::daemon::Daemon;
use crate::sessions::NotOneSession;

pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";

impl Daemon {
    /// The open session that the words name for a caller of the profile. Go looks among the crew too, which is not read yet.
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

    /// Queues a look at the conversations that wait to be kept. None is kept yet, so nothing waits.
    pub async fn keep_conversations_at_start(&self, _: &Runner) {}
}
