use attn_foundation::command::HandlerError;
use attn_protocol::TerminalText;
use std::sync::Arc;

use attn_rt::CancelCtx;
use attn_store::SessionExitScreen;
use attn_terminals::ptybackend::ExitInfo;
use attn_terminals::ptybackend::Kind;

use crate::daemon::Daemon;

const NOT_CONVERTED: &str = "typing into a terminal is not converted";

/// The text as the keys that type it. Nothing types yet.
pub fn typed_shell_input(text: &str, _reads_pastes: bool) -> String {
    text.into()
}

impl Daemon {
    /// The end of a terminal whose launch is not over. Its screen is not read, because no agent is launched yet.
    pub async fn hold_exit(&self, session: &str, info: &ExitInfo) -> SessionExitScreen {
        let saved = self.store.session_exit_screen(session).await;
        saved.unwrap_or_else(|| SessionExitScreen {
            session_id: session.into(),
            exit_code: info.exit_code.into(),
            exit_signal: info.signal.clone(),
            ..SessionExitScreen::default()
        })
    }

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

    pub fn kick_ask_terminal_settling(&self) {}

    pub fn kick_move_check_terminal_settling(&self) {}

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

    /// Whether attn itself holds every terminal of the session, for a check of a move of the home. No move runs here yet.
    pub fn held_in_place_of_panes(&self, _session: &str) -> bool {
        false
    }

    /// Of a session on this machine only: this daemon has no outpost.
    pub async fn session_live(&self, _: &CancelCtx, session: &str) -> bool {
        self.session_has_live_worker(session).await
    }

    /// Runs `write` once the shell drew its first prompt. No terminal waits for a prompt yet.
    pub async fn at_first_prompt(
        &self,
        _: &CancelCtx,
        _terminal: &str,
        _session: &str,
        _write: impl AsyncFnOnce(&CancelCtx) -> Result<(), HandlerError>,
    ) -> Result<(), HandlerError> {
        Err(NOT_CONVERTED.into())
    }

    pub async fn shell_reads_pastes(&self, _: &CancelCtx, _terminal: &str) -> bool {
        false
    }

    pub async fn read_terminal_screen(
        &self,
        _: &CancelCtx,
        _terminal: &str,
    ) -> Result<TerminalText, HandlerError> {
        Err(NOT_CONVERTED.into())
    }

    pub async fn write_terminal(
        &self,
        _: &CancelCtx,
        _terminal: &str,
        _data: String,
    ) -> Result<(), HandlerError> {
        Err(NOT_CONVERTED.into())
    }
}
