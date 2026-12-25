use std::sync::Arc;

use attn_harness::Error;
use attn_links::bridge::Conn;
use attn_rt::receive::PartError;
use attn_rt::socket;

use crate::daemon::Daemon;

impl Daemon {
    /// The bridge from this outpost to its home. None is ever open yet.
    pub async fn home_conn(&self) -> Result<Conn, PartError> {
        let status = self.enrollment_status();
        let name = match status.home_name.as_str() {
            "" => status.copied_from(),
            name => name,
        };
        Err(format!("{name} is unreachable; this needs it now").into())
    }

    /// The bridge from this home to an outpost. None is ever open yet.
    pub async fn outpost_conn(&self, host: &str) -> Result<Conn, PartError> {
        Err(format!("{host} is unreachable; this needs it now").into())
    }

    /// Has the home answer a socket command that belongs there.
    pub async fn forward(&self, _: &str, _: &[u8], _: &mut socket::Conn) -> Result<(), PartError> {
        self.home_conn().await.map(|_| ())
    }
}

pub struct BridgeSession;

impl BridgeSession {
    pub fn active(&self) -> bool {
        false
    }

    pub fn recovered(&self) -> bool {
        false
    }
}

/// Which machine a call came from.
pub struct Origin {
    pub host: String,
    pub name: String,
}

/// What other machines run and answer. None is connected yet.
impl Daemon {
    pub async fn session_unreachable(&self, _: &str) -> bool {
        false
    }

    pub async fn outpost_session_for(&self, host: &str) -> Result<Arc<BridgeSession>, Error> {
        Err(format!("machine {host} is not connected").into())
    }

    pub fn outpost_unreachable(&self, _: &Error) -> bool {
        false
    }

    pub fn bridge_answered(&self, _: &Error) -> bool {
        true
    }

    pub async fn copied_session(&self, session: &str) -> bool {
        let host = self.store.session_host(session).await;
        host.is_some_and(|(_, copied)| copied)
            || !self
                .store
                .session_runtime_records(session)
                .await
                .home_id
                .is_empty()
    }

    pub async fn machine_id_of(&self, host: &str) -> String {
        host.into()
    }
}
