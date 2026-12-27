use std::sync::Arc;

use crate::prelude::*;
use attnd_state::daemon::websocket::WsClient;

/// Who holds a document open: a client, by the id it has in the document, or the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    Client(String),
    Daemon,
}

/// A client that asked for a document while it showed the profile.
#[derive(Clone, Copy)]
pub struct Opening<'a> {
    pub client: &'a Arc<WsClient>,
    pub profile_id: &'a str,
}

impl Opening<'_> {
    /// Whether the client let go of its documents already, so that nothing would take it out of one it joins now.
    pub fn is_over(self) -> bool {
        self.client.gone.is_cancelled() || !shows(self.client, self.profile_id)
    }
}

pub fn shows(client: &WsClient, profile_id: &str) -> bool {
    client.is_trusted() || client.selected_profile() == profile_id
}
