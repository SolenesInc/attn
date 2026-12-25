use std::sync::Arc;

use attn_harness::Error;
use attn_links::bridge::Conn;
use attn_machine::machinevitals::{Sampler, Vitals};
use attn_protocol::CopyRow;
use attn_rt::CancelCtx;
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

    pub async fn machine_vitals(
        &self,
        ctx: &CancelCtx,
        folders: &[String],
    ) -> Result<Vitals, String> {
        let sampler = Sampler::new(self.clock.clone());
        sampler.read(ctx, folders, true).await
    }

    /// The name of an outpost. None is paired yet.
    pub async fn outpost_name(&self, host: &str) -> String {
        host.into()
    }
}

impl Daemon {
    /// Whether the session is a copy of the home's while no bridge to the home is up. No session is copied yet.
    pub fn away_from_home(&self, _session: &str) -> bool {
        false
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

impl Daemon {
    /// Applies what the home saved of a session here. No bridge to the home is up yet.
    pub async fn apply_session_copy(&self, _: &CancelCtx, _: Vec<CopyRow>) -> Result<(), Error> {
        Err("the home saved the switch, and this machine no longer reaches it to apply the session's copy".into())
    }

    /// The machine that asked over a bridge. None for a call from this machine, as every call is until a bridge opens.
    pub fn origin_of(&self, _: &CancelCtx) -> Option<Origin> {
        None
    }

    /// The terminals of the session that run on its machine, or may run there, without those just removed.
    pub async fn running_session_terminals(
        self: &Arc<Self>,
        session: &str,
        removed: &[String],
    ) -> Vec<String> {
        let live = self.local_live_terminals();
        let mut running = self.terminals.of(session);
        running.retain(|terminal| live.contains(terminal) && !removed.contains(terminal));
        running
    }
}

impl Daemon {
    /// Refuses when the machine that runs the session is not connected.
    pub async fn require_session_host(&self, id: &str) -> Result<(), Error> {
        match &*self.session_host(id).await {
            "" => Ok(()),
            host => self.outpost_conn(host).await.map(drop),
        }
    }

    pub async fn unreachable_session_host(&self, id: &str) -> Option<String> {
        let host = self.session_host(id).await;
        if host.is_empty() || self.outpost_conn(&host).await.is_ok() {
            return None;
        }
        Some(host)
    }
}

impl Daemon {
    /// Tells the connection to a machine that the terminal of its command ended. None runs one yet.
    pub async fn release_outpost_command(&self, _session: &str, _outpost: &str, _code: i64) {}
}
