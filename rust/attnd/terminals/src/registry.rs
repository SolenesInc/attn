use attn_protocol::ChatSignInPlace;

use crate::prelude::*;
use attnd_base::terminals::registry::now;
use attnd_macros::methods;
use attnd_state::terminals::registry::{Ending, Expected, Terminals};

#[methods]
impl Terminals {
    /// Every binding, by its terminal's id.
    pub fn bindings(&self) -> Vec<attn_protocol::TerminalBinding> {
        let given = |id: &String| Some(id.clone()).filter(|id| !id.is_empty());
        let registry = self.mu.lock();
        let shown = registry.by_id.iter();
        let mut bindings: Vec<_> = shown
            .map(|(id, shown)| attn_protocol::TerminalBinding {
                terminal_id: attn_protocol::TerminalID::new(id),
                session_id: attn_protocol::SessionID::new(&shown.session),
                ask_id: given(&shown.holder.ask),
                move_check: given(&shown.holder.move_check),
                chat_sign_in: given(&shown.holder.chat_sign_in)
                    .map(|agent| ChatSignInPlace { agent }),
            })
            .collect();
        bindings.sort_by(|a, b| a.terminal_id.cmp(&b.terminal_id));
        bindings
    }

    pub fn expect(&self, terminal: &str, session: &str, copied: bool) {
        let expected = Expected {
            session: session.into(),
            copied,
            started: None,
            started_from: None,
        };
        self.mu.lock().expected.insert(terminal.into(), expected);
    }

    pub fn note_ending(&self, terminal: &str, session: &str) {
        let mut registry = self.mu.lock();
        let shown = registry.by_id.get(terminal);
        let ended = registry.ending.get(terminal);
        let copied = shown.is_some_and(|shown| shown.session == session && shown.copied)
            || ended.is_some_and(|ended| ended.session == session && ended.copied);
        let ending = Ending {
            session: session.into(),
            copied,
            at: now(),
        };
        registry.end(terminal.into(), ending);
    }

    pub fn forget_ending(&self, terminal: &str) {
        self.mu.lock().ending.remove(terminal);
    }

    /// The exit that comes next is one the user asked for.
    pub fn note_stop(&self, terminal: &str) {
        self.mu.lock().stops.insert(terminal.into());
    }

    pub fn note_replaced(&self, terminal: &str, lifecycle: String) {
        let mut registry = self.mu.lock();
        let replaced = registry.replaced.entry(terminal.into());
        replaced.or_default().push(lifecycle);
    }

    pub fn forget_replaced(&self, terminal: &str) {
        self.mu.lock().replaced.remove(terminal);
    }

    pub fn title(&self, terminal: &str) -> String {
        let registry = self.mu.lock();
        registry.titles.get(terminal).cloned().unwrap_or_default()
    }
}
