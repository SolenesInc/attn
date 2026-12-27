use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The key under which a client's commands to the session run one after the other.
    pub fn session_order(&self, session: &str) -> String {
        let first = self.terminals.of(session).into_iter().next();
        first.unwrap_or_else(|| format!("session/{session}"))
    }
}
