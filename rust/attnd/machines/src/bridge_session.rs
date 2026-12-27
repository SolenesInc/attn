//! One bridge for as long as it is the one in use, and the work that runs because of it.

use std::sync::atomic::Ordering;

use attnd_macros::methods;
use attnd_state::machines::bridge_session::BridgeSession;

#[methods]
impl BridgeSession {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn mark_recovered(&self) {
        self.recovered.store(true, Ordering::Release);
    }

    /// Nothing starts any more, and what runs is told to end.
    pub fn cancel(&self) {
        *self.closed.lock() = true;
        self.cancel.cancel();
    }

    /// Returns once the bridge and everything that `start` began have ended. So nothing that `start` began may await it.
    pub async fn close(&self) {
        self.cancel();
        self.conn.close().await;
        let mut started = self.started.subscribe();
        let _ = started.wait_for(|running| *running == 0).await;
    }
}
