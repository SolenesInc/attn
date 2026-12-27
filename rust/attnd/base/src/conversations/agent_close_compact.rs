use std::collections::HashMap;

use attn_protocol::SessionID;
use attn_session_monitor::Delivery;

use attnd_macros::methods;
use attnd_state::conversations::agent_close_compact::{Compactions, Pending, PluginCompactTarget};

#[methods]
impl Pending {
    fn compact(&self) -> Delivery {
        Delivery::compacting(&format!("{}-{}", self.asked.key, self.retries))
    }
}

#[methods]
impl Compactions {
    pub fn forget(&self, session: &str) {
        self.0.lock().remove(session);
    }

    fn with_input<'a>(
        all: &'a mut HashMap<SessionID, Pending>,
        session: &str,
        input: &str,
    ) -> Option<&'a mut Pending> {
        let pending = all.get_mut(session)?;
        (pending.compact().id.to_string() == input).then_some(pending)
    }

    pub fn bind_plugin(&self, session: &str, input: &str, target: &PluginCompactTarget) -> bool {
        let mut all = self.0.lock();
        let pending = Compactions::with_input(&mut all, session, input);
        pending
            .map(|pending| pending.plugin_target = Some(target.clone()))
            .is_some()
    }

    pub fn unbind_plugin(&self, session: &str, input: &str, target: &PluginCompactTarget) {
        let mut all = self.0.lock();
        if let Some(pending) = Compactions::with_input(&mut all, session, input) {
            pending.plugin_target.take_if(|bound| bound == target);
        }
    }

    pub fn plugin_matches(&self, session: &str, input: &str, target: &PluginCompactTarget) -> bool {
        let mut all = self.0.lock();
        let pending = Compactions::with_input(&mut all, session, input);
        let bound = pending.and_then(|pending| pending.plugin_target.as_ref());
        bound == Some(target) && !target.run.is_empty()
    }
}
