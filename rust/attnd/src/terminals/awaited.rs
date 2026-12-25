use std::collections::HashSet;

use attn_protocol::SessionID;
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

/// Which terminals live and what they show.
impl Daemon {
    pub async fn live_sessions(&self) -> HashSet<SessionID> {
        let live = self.backend.terminal_ids().into_iter();
        live.filter_map(|terminal| self.terminals.showing(&terminal))
            .collect()
    }

    pub async fn report_terminal_title(&self, _: &str) {}
}
