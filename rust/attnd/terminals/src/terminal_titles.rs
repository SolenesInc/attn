//! What the program in a terminal calls itself.

use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_protocol::SessionLedgerEntry;
use attn_store::default_session_label;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn handle_pty_title(self: &Arc<Self>, terminal: &str, title: String) {
        self.terminals.set_title(terminal, title);
        if let Some(session) = self.terminals.showing(terminal) {
            self.report_terminal_title(&session).await;
        }
    }

    pub async fn report_terminal_title(self: &Arc<Self>, session: &str) {
        if let Some(monitor) = self.session_monitor(session) {
            let terminal = self.primary_terminal(session).await;
            let title = self.terminals.title(terminal.as_str());
            monitor.report_terminal_title(&title).await;
        }
    }

    pub fn decorate_ledger_entry_with_title(&self, entry: &mut SessionLedgerEntry) {
        let closed = entry.closed_at.as_deref().is_some_and(|at| !at.is_empty());
        if entry.agent != AGENT_SHELL || !entry.label.is_empty() || closed {
            return;
        }
        let title = self.session_terminal_title(entry.id.as_str());
        entry.label = title.unwrap_or_else(|| {
            default_session_label(entry.directory.as_unverified_str(), entry.id.as_str())
        });
    }
}
