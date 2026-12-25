use attn_links::bridge::Conn;
use attn_machine::machinevitals::{Sampler, Vitals};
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
