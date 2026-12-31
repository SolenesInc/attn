use std::collections::HashSet;

use attn_protocol::SessionID;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn live_sessions(&self) -> HashSet<SessionID> {
        let live = self.live_terminals().await.into_iter();
        live.filter_map(|terminal| self.terminals.showing(terminal.as_str()))
            .map(SessionID::new)
            .collect()
    }
}
