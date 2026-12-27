use attn_store::ProfileStore;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;

#[methods]
impl Daemon {
    pub fn client_store(&self, client: &WsClient) -> ProfileStore {
        self.store.for_profile(&client.selected_profile())
    }
}
