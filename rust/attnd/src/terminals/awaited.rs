use attn_foundation::command::HandlerError;
use attn_protocol::TerminalText;
use attn_rt::CancelCtx;
use std::collections::HashSet;

use attn_protocol::SessionID;

use crate::daemon::Daemon;

const NOT_CONVERTED: &str = "typing into a terminal is not converted";

/// The text as the keys that type it. Nothing types yet.
pub fn typed_shell_input(text: &str, _reads_pastes: bool) -> String {
    text.into()
}

impl Daemon {
    pub fn kick_ask_terminal_settling(&self) {}

    pub fn kick_move_check_terminal_settling(&self) {}

    pub async fn live_sessions(&self) -> HashSet<SessionID> {
        let live = self.backend.terminal_ids().into_iter();
        live.filter_map(|terminal| self.terminals.showing(&terminal))
            .collect()
    }

    /// The key under which a client's commands to the session run one after the other.
    pub fn session_order(&self, session: &str) -> String {
        let first = self.terminals.of(session).into_iter().next();
        first.unwrap_or_else(|| format!("session/{session}"))
    }

    /// Whether attn itself holds every terminal of the session, for a check of a move of the home. No move runs here yet.
    pub fn held_in_place_of_panes(&self, _session: &str) -> bool {
        false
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
