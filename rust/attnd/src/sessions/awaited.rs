use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_store::SessionClose;

use crate::daemon::Daemon;

impl Daemon {
    /// Ends the terminals of a session whose folder goes, and closes it for the user. An agent is not drained first, because
    /// none runs here yet.
    pub async fn close_session_of_deleted_worktree(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<(), String> {
        let terminals = self.terminals.of(id);
        if let Err(err) = self.terminate_session_runtime_checked(id, &terminals).await {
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
        self.terminate_session_async(teardown).await;
        Ok(())
    }

    /// Whether an adapter of the harness does not know yet that its program is installed. None for a harness that this
    /// daemon does not know, as it knows none yet.
    #[expect(dead_code, reason = "no launch of an agent is converted")]
    pub async fn harness_checking(&self, _: &str) -> Option<bool> {
        None
    }
}
