use std::sync::Arc;

use attn_rt::CancelCtx;
use attn_terminals::ptybackend::Kind;

use crate::daemon::Daemon;

impl Daemon {
    /// Whether the session has a running terminal that is not among the closing ones. The caller holds `lock_end` of the
    /// session. Go also counts the terminals that run on an outpost; this daemon has no outpost.
    pub fn others_run(&self, session: &str, closing: &[String]) -> bool {
        let live = self.backend.terminal_ids();
        let mut shown = self.terminals.of(session).into_iter();
        shown.any(|id| live.contains(&id) && !closing.contains(&id))
    }

    /// Ends the terminal, unless it is the last one of the session that runs, which the answer then says.
    pub async fn close_terminal(self: &Arc<Self>, session: &str, terminal: &str) -> bool {
        let _lifecycle = self.sessions.lifecycles().lock(session).await;
        let _ends = self.terminals.lock_end(session.into()).await;
        if !self.others_run(session, &[terminal.to_string()]) {
            return true;
        }
        let ctx = CancelCtx::background();
        match self.backend.kill(&ctx, terminal, libc::SIGTERM).await {
            Err(err) if !err.is(Kind::SessionNotFound) => {
                self.logf(&format!("stopping terminal {terminal}: {err}"));
            }
            _ => {}
        }
        self.drop_terminal(terminal).await;
        false
    }

    pub async fn drop_terminal(self: &Arc<Self>, terminal: &str) {
        self.terminals.forget_title(terminal);
        self.remove_retrying(terminal, "").await;
        match self.store.remove_terminal_tile(terminal).await {
            Ok(Some(desktop)) => self.publish_arrangement_changed(&desktop.profile_id).await,
            Ok(None) => {}
            Err(err) => self.logf(&format!("removing the tile of terminal {terminal}: {err}")),
        }
    }

    /// The terminal that stands for the session: a live one when it has several.
    pub fn primary_terminal(&self, session: &str) -> Option<String> {
        let shown = self.terminals.of(session);
        if shown.len() > 1 {
            let live = self.backend.terminal_ids();
            if let Some(id) = shown.iter().find(|id| live.contains(id)) {
                return Some(id.clone());
            }
        }
        shown.into_iter().next()
    }

    /// The key under which a client's commands to the session run one after the other.
    pub fn session_order(&self, session: &str) -> String {
        self.primary_terminal(session)
            .unwrap_or_else(|| format!("session/{session}"))
    }
}
