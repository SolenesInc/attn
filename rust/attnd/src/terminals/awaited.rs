use std::collections::HashSet;

use attn_protocol::SessionID;

use crate::daemon::Daemon;

impl Daemon {
    pub fn kick_ask_terminal_settling(&self) {}

    pub async fn live_sessions(&self) -> HashSet<SessionID> {
        let live = self.backend.terminal_ids().into_iter();
        live.filter_map(|terminal| self.terminals.showing(&terminal))
            .collect()
    }

    /// The key under which a client's commands to the session run one after the other.
    pub fn session_order(&self, session: &str) -> String {
        let first = self.terminals.of(session).into_iter().next();
        first.unwrap_or_else(|| format!("session/{session}"))
    }
}
