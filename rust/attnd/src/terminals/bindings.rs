use std::sync::Arc;

use attn_protocol::TerminalBinding;
use serde_json::{Map, json};

use crate::daemon::{Daemon, Features, Step};

pub const TERMINAL_BINDINGS_UPDATED: &str = "terminal_bindings_updated";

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

impl Daemon {
    async fn load_terminals(self: &Arc<Self>) -> Result<(), String> {
        let shown = Arc::downgrade(self);
        let sync = move |bindings: Vec<_>| {
            if let Some(d) = shown.upgrade() {
                d.terminals.sync(&bindings);
            }
        };
        let listening = self.store.on_terminal_bindings(sync).await;
        listening.map_err(|err| err.to_string())
    }

    /// What holds a terminal is told only to the profile of its session.
    async fn terminal_bindings_shown_in(&self, profile_id: &str) -> Vec<TerminalBinding> {
        let mut shown = Vec::new();
        for binding in self.terminals.bindings() {
            let mut wire = TerminalBinding {
                terminal_id: binding.terminal_id,
                session_id: binding.session_id,
                move_check: Some(binding.move_check).filter(|id| !id.is_empty()),
                ..TerminalBinding::default()
            };
            let ask_id = Some(binding.ask_id).filter(|id| !id.is_empty());
            let chat_sign_in = Some(binding.chat_sign_in).filter(|place| !place.agent.is_empty());
            if ask_id.is_some() || chat_sign_in.is_some() {
                let session = self.store.session(&wire.session_id).await;
                if session.is_some_and(|session| {
                    !profile_id.is_empty() && session.profile_id == profile_id
                }) {
                    (wire.ask_id, wire.chat_sign_in) = (ask_id, chat_sign_in);
                }
            }
            shown.push(wire);
        }
        shown
    }
}
