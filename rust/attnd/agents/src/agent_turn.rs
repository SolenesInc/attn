use std::sync::Arc;

use attn_protocol::{AgentTurnAction, AgentTurnOutcome};
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn agent_turn(
        self: &Arc<Self>,
        session: &str,
        action: AgentTurnAction,
    ) -> Result<AgentTurnOutcome, PartError> {
        let asked = self.monitor_command(session, "agent_turn", None, action.as_str());
        Ok(asked.await?.outcome.unwrap_or_default())
    }

    /// Whether the session runs for a notification alone, which its user is not told of.
    pub async fn in_notification_run(self: &Arc<Self>, session: &str) -> bool {
        let view = self.session_runtime_view(session).await;
        view.is_some_and(|view| view.notification_run)
    }
}
