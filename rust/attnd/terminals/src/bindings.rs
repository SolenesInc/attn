use std::sync::Arc;

use attn_protocol::TerminalBinding;
use serde_json::{Map, json};

use crate::prelude::*;
use attnd_base::terminals::bindings::TERMINAL_BINDINGS_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.step(Step::LoadTerminals, |d, _| async move {
        d.load_terminals().await
    });
    f.snapshot_also_without_profile(TERMINAL_BINDINGS_UPDATED, |d, profile| async move {
        let bindings = d.terminal_bindings_shown_in(&profile).await;
        Ok(Map::from_iter([(
            "terminal_bindings".into(),
            json!(bindings),
        )]))
    });
    f.first_screen(|d, profile| async move {
        let bindings = d.terminal_bindings_shown_in(&profile).await;
        let shown = (!bindings.is_empty()).then(|| ("terminal_bindings".into(), json!(bindings)));
        Ok(shown.into_iter().collect())
    });
}

#[methods]
impl Daemon {
    async fn load_terminals(self: &Arc<Self>) -> Result<(), String> {
        let shown = Arc::downgrade(self);
        let sync = move |bindings: Vec<_>| {
            if let Some(d) = shown.upgrade() {
                d.terminals.sync(&bindings);
                d.kick_monitor_terminals();
            }
        };
        let listening = self.store.on_terminal_bindings(sync).await;
        listening.map_err(|err| err.to_string())
    }

    /// What holds a terminal is told only to the profile of its session.
    async fn terminal_bindings_shown_in(&self, profile_id: &str) -> Vec<TerminalBinding> {
        let mut shown = self.terminals.bindings();
        for binding in &mut shown {
            if binding.ask_id.is_none() && binding.chat_sign_in.is_none() {
                continue;
            }
            let session = self.store.session(&binding.session_id).await;
            let theirs = |profile: String| !profile_id.is_empty() && profile == profile_id;
            if !session.is_some_and(|session| theirs(session.profile_id)) {
                (binding.ask_id, binding.chat_sign_in) = (None, None);
            }
        }
        shown
    }
}
