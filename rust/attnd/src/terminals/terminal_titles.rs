//! What the program in a terminal calls itself.

use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_protocol::SessionLedgerEntry;
use attn_store::default_session_label;

use crate::daemon::Daemon;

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
            let title = self.terminals.title(&terminal);
            monitor.report_terminal_title(&title).await;
        }
    }

    #[expect(dead_code, reason = "the closed sessions are not listed yet")]
    pub fn decorate_ledger_entry_with_title(&self, entry: &mut SessionLedgerEntry) {
        let closed = entry.closed_at.as_deref().is_some_and(|at| !at.is_empty());
        if entry.agent != AGENT_SHELL || !entry.label.is_empty() || closed {
            return;
        }
        let title = self.session_terminal_title(&entry.id);
        entry.label = title.unwrap_or_else(|| default_session_label(&entry.directory, &entry.id));
    }
}
