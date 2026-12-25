use std::sync::Arc;

use serde_json::json;

use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;

impl Daemon {
    /// The modules that the client's profile shows. None is loaded yet.
    pub fn send_module_sources(&self, client: &Arc<WsClient>) {
        self.send_to_client(
            client,
            &json!({"event": "module_sources", "modules": [], "profile_id": client.selected_profile()}),
        );
    }
}
