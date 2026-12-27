use std::sync::Arc;

use attnd_macros::methods;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::monitor::attention::outposts::Outposts;

#[methods]
impl Outposts {
    /// Whether the machine's sessions are taken up for the first time, or None when this link was looked at.
    fn begin(&mut self, host: &str, link: &Arc<BridgeSession>) -> Option<bool> {
        let known = self.checking.get(host);
        if known.is_some_and(|known| Arc::ptr_eq(known, link)) {
            return None;
        }
        self.checking.insert(host.into(), link.clone());
        Some(!self.started.contains(host))
    }
}
