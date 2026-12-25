use std::collections::HashSet;

use attn_protocol::SessionID;
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

/// Which terminals live and what they show.
impl Daemon {
    pub async fn session_live(&self, _: &CancelCtx, _: &str) -> bool {
        false
    }

    pub async fn primary_terminal(&self, session: &str) -> String {
        let mut terminals = self.terminals.of(session);
        if terminals.len() > 1 {
            let live = self.backend.terminal_ids();
            terminals.sort_by_key(|terminal| !live.contains(terminal));
        }
        terminals.into_iter().next().unwrap_or_default()
    }

    pub async fn live_sessions(&self) -> HashSet<SessionID> {
        let live = self.backend.terminal_ids().into_iter();
        live.filter_map(|terminal| self.terminals.showing(&terminal))
            .collect()
    }

    pub async fn report_terminal_title(&self, _: &str) {}

    pub async fn session_in_terminal(&self, terminal: &str) -> SessionID {
        let shown = self.terminals.showing(terminal.trim());
        shown.unwrap_or_default()
    }
}
