use attn_protocol::{AgentTurnAction, AgentTurnOutcome};
use attn_rt::receive::PartError;

use std::sync::Arc;

use crate::daemon::Daemon;

impl Daemon {
    #[expect(dead_code, reason = "agent_turn, which asks for it, is not converted")]
    pub async fn agent_turn(
        self: &Arc<Self>,
        session: &str,
        action: AgentTurnAction,
    ) -> Result<AgentTurnOutcome, PartError> {
        let asked = self.monitor_command(session, "agent_turn", None, &action);
        Ok(asked.await?.outcome.unwrap_or_default())
    }

    /// Whether the session runs for a notification alone, which its user is not told of.
    pub async fn in_notification_run(self: &Arc<Self>, session: &str) -> bool {
        let view = self.session_runtime_view(session).await;
        view.is_some_and(|view| view.notification_run)
    }
}
