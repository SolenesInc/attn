use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_harness::Error;
use attn_harness::harness::{Adoption, Receipt};
use attn_store::SessionClose;

use super::harness_events::refused;
use crate::daemon::{COMMANDS_INSTEAD, Daemon};

impl Daemon {
    /// Ends the terminals of a session whose folder goes, and closes it for the user. An agent is not drained first, because
    /// none runs here yet.
    pub async fn close_session_of_deleted_worktree(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<(), Error> {
        let terminals = self.terminals.of(id);
        if let Err(err) = self
            .terminate_session_runtime_checked(id, &terminals, libc::SIGTERM)
            .await
        {
            self.logf(&format!(
                "session teardown failed for {id}: requested=SIGTERM error={err}"
            ));
        }
        let closed = SessionClose {
            by: Some(Actor::USER),
            reason: "worktree deleted".into(),
            ..SessionClose::default()
        };
        let teardown = self.begin_session_close(id, closed, None).await?;
        self.finish_session_close(teardown).await;
        Ok(())
    }

    /// Whether an adapter of the harness does not know yet that its program is installed. None for a harness that this
    /// daemon does not know, as it knows none yet.
    #[expect(dead_code, reason = "no launch of an agent is converted")]
    pub async fn harness_checking(&self, _: &str) -> Option<bool> {
        None
    }
}

impl Daemon {
    /// Takes in a conversation that the harness's server started beside one of a session.
    pub async fn adopt_server_conversation(&self, adoption: &Adoption) -> Option<Receipt> {
        let refusal = format!(
            "adopting conversation {} is not converted: {COMMANDS_INSTEAD}",
            adoption.conversation
        );
        Some(refused(refusal.into()))
    }

    /// Gives a linked harness the session's new name.
    pub async fn link_renamed(&self, _session: &str, _label: &str) {}
}
