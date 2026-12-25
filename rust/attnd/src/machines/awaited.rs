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
