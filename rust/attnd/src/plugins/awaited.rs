use std::sync::Arc;

use crate::daemon::Daemon;
use crate::daemon::websocket::{Outbound, WsClient};

impl Daemon {
    /// The harnesses that Go names for a machine where none is installed.
    pub fn send_harness_catalog(&self, client: &Arc<WsClient>) {
        self.send_outbound(
            client,
            Outbound::Text(include_str!("harness_catalog.json").to_string()),
        );
    }
}
