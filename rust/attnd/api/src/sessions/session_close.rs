use std::sync::Arc;

use attn_rt::receive::in_order_beside;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;

#[methods]
impl Daemon {
    /// Runs the work of a client behind what the terminal of a session on an outpost still waits for, while the client's
    /// other commands go on.
    pub async fn beside_in_order_of(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        session: &str,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        let terminal = self.primary_terminal(session).await;
        in_order_beside(&self.life, client, terminal.as_str(), work).await;
    }
}
