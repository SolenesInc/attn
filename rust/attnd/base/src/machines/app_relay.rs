use std::sync::atomic::Ordering;

use attnd_macros::methods;
use attnd_state::machines::app_relay::AppRelay;

#[methods]
impl AppRelay {
    /// The connection became a WebSocket, so it lasts until `end`.
    pub fn upgrade(&self) {
        self.upgraded.store(true, Ordering::Release);
    }

    pub fn end(&self) {
        self.served.cancel();
    }
}
