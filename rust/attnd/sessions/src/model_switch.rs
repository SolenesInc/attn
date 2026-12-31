//! Records the model that a terminal's agent goes on with after a switch made inside it.

use std::sync::Arc;

use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_protocol::HookModelSwitchedMessage;
use attn_rt::bus::Event;
use attn_rt::receive::{Recovery, SocketCaller, within_profile};
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_LAUNCH_CHANGED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::hook_model_switched,
        within_profile(|d: &Daemon, profile, m: &HookModelSwitchedMessage| {
            Box::pin(d.require_terminal_in_profile(profile, m.id.as_str()))
        }),
        Recovery::Served,
    );
}

#[methods]
impl Daemon {
    async fn hook_model_switched(
        self: Arc<Self>,
        _: SocketCaller,
        m: HookModelSwitchedMessage,
    ) -> Value {
        match self.record_model_switch(m).await {
            Ok(()) => json!({"ok": true}),
            Err(err) => json!({"ok": false, "error": err.to_string()}),
        }
    }

    async fn record_model_switch(
        self: &Arc<Self>,
        m: HookModelSwitchedMessage,
    ) -> Result<(), Error> {
        let model = m.to_model.trim();
        if model.is_empty() {
            return Err("missing model".into());
        }
        let id = self.session_in_terminal(m.id.as_str()).await;
        let facts = vec![Event::new(SESSION_LAUNCH_CHANGED, &id)];
        let model = LaunchModel::recorded(model);
        if self.store.set_terminal_model(&id, model, facts).await? {
            self.announce_committed().await;
        }
        Ok(())
    }
}
