use std::sync::Arc;

use attn_rt::KeyedGuard;

use crate::prelude::*;
use attnd_state::daemon::Daemon;

/// Held while the end of a session's terminals is settled.
pub struct TerminalEnds {
    pub d: Arc<Daemon>,
    pub session: String,
    pub _held: KeyedGuard<String>,
}

impl TerminalEnds {
    /// Whether another terminal of the session runs than those that close.
    pub async fn others_run(&self, closing: &[&str]) -> bool {
        let live = self.d.live_terminals().await;
        let shown = self.d.terminals.of(&self.session);
        let mut others = shown
            .iter()
            .filter(|terminal| !closing.contains(&&terminal[..]));
        others.any(|terminal| live.contains(terminal.as_str()))
    }

    /// False when the session runs on in its other terminals, and then this one is dropped.
    pub async fn end_terminal(&self, terminal: &str) -> bool {
        if !self.others_run(&[terminal]).await {
            return true;
        }
        self.d.drop_terminal(terminal).await;
        false
    }
}
