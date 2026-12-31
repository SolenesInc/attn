//! Which terminals run now, on this machine and on its outposts.

use std::collections::HashSet;

use attn_protocol::TerminalID;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub fn local_live_terminals(&self) -> HashSet<TerminalID> {
        self.backend
            .terminal_ids()
            .into_iter()
            .map(TerminalID::new)
            .collect()
    }

    pub async fn live_terminals(&self) -> HashSet<TerminalID> {
        let mut live = self.local_live_terminals();
        for binding in self.terminals.bindings() {
            let place = self.session_place(binding.session_id.as_str()).await;
            if place.outpost().is_empty() {
                continue;
            }
            if self
                .store
                .load_runtime_record(binding.session_id.as_str())
                .await
                .is_some_and(|loaded| loaded.record.core.live)
            {
                live.insert(binding.terminal_id);
            }
        }
        live
    }

    /// The terminal that a session is reached through: the first that runs, or else its first. Empty for one with none.
    pub async fn primary_terminal(&self, session: &str) -> TerminalID {
        let mut shown = self.terminals.of(session);
        if shown.len() > 1 {
            let live = self.live_terminals().await;
            if let Some(at) = shown
                .iter()
                .position(|terminal| live.contains(terminal.as_str()))
            {
                return TerminalID::new(shown.swap_remove(at));
            }
        }
        shown
            .into_iter()
            .next()
            .map(TerminalID::new)
            .unwrap_or_default()
    }
}
