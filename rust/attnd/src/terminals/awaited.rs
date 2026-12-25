use std::collections::HashSet;
use std::sync::Arc;

use attn_protocol::SessionID;
use attn_rt::CancelCtx;
use attn_terminals::ptybackend::Kind;

use crate::daemon::Daemon;

impl Daemon {
    /// Whether the session has a running terminal that is not among the closing ones. The caller holds `lock_end` of the
    /// session. Go also counts the terminals that run on an outpost; this daemon has no outpost.
    pub fn others_run(&self, session: &str, closing: &[String]) -> bool {
        let live = self.backend.terminal_ids();
        let mut shown = self.terminals.of(session).into_iter();
        shown.any(|id| live.contains(&id) && !closing.contains(&id))
    }
}

/// Which terminals live and what they show.
impl Daemon {
    pub async fn live_sessions(&self) -> HashSet<SessionID> {
        let live = self.backend.terminal_ids().into_iter();
        live.filter_map(|terminal| self.terminals.showing(&terminal))
            .collect()
    }

    pub async fn report_terminal_title(&self, _: &str) {}
}
