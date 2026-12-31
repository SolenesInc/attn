use attn_git::checkout::LocalPath;
use attn_protocol::Session;

use crate::prelude::*;
use attnd_base::daemon::machine_path::Machine;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn session_place(&self, session: &str) -> Machine {
        if session.is_empty() {
            return Machine::default();
        }
        match self.store.session_host(session).await {
            None => Machine::default(),
            Some((_, true)) => self.machine_for(""),
            Some((host, false)) => self.machine_for(&host),
        }
    }

    /// Whether the id is the one of this machine. An empty one is.
    pub fn is_here(&self, host: &str) -> bool {
        host.is_empty() || host == self.store.machine_id()
    }

    /// Neither on an outpost nor copied from one.
    pub async fn runs_here(&self, session: &Session) -> bool {
        if session.host.is_some() {
            return false;
        }
        let place = self.store.session_host(session.id.as_str()).await;
        let copied = place.is_some_and(|(_, copied)| copied);
        !copied
            && self
                .store
                .session_runtime_home_id(session.id.as_str())
                .await
                .is_empty()
    }

    /// The folder of a session of this machine, or None when it is on an outpost or empty.
    pub async fn local_directory(&self, session: &Session) -> Option<LocalPath> {
        let place = self.store.session_host(session.id.as_str()).await;
        let here = place.is_some_and(|(host, copied)| copied || self.is_here(&host));
        if !here || session.id.is_empty() {
            return None;
        }
        let trimmed = session.directory.trimmed();
        if trimmed.is_empty() {
            return None;
        }
        Some(LocalPath::saved_here(
            &trimmed,
            "session_host confirmed this machine",
        ))
    }
}
