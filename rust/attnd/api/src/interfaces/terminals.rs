use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_protocol::{
    GetScreenSnapshotMessage, GetScreenSnapshotResultMessage, KillSessionMessage, SessionID,
    SessionLedgerEntry, TerminalID, TerminalText,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{From, PartError};
use attn_terminals::ptybackend;
use attn_terminals::ptybackend::{AttachOptions, Error, ExitInfo};

use crate::terminals::terminal_end::TerminalEnds;
use attnd_base::terminals::terminal_stream::Shown;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::terminals::pty_size_owner::{ClientId, PtySize};

#[interface(terminals)]
pub trait TerminalsInterface {
    async fn live_sessions(&self) -> HashSet<SessionID>;
    fn kick_ask_terminal_settling(self: &Arc<Self>);
    fn local_live_terminals(&self) -> HashSet<TerminalID>;
    async fn live_terminals(&self) -> HashSet<TerminalID>;
    async fn primary_terminal(&self, session: &str) -> TerminalID;
    fn runs_on_another_build(&self, terminal: &str) -> bool;
    async fn wait_for_first_prompt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<(), HandlerError>;
    async fn shell_reads_pastes(self: &Arc<Self>, ctx: &CancelCtx, terminal: &str) -> bool;
    async fn read_terminal_screen(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<TerminalText, PartError>;
    async fn write_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        data: String,
    ) -> Result<(), PartError>;
    async fn type_first_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        session: &str,
        line: &str,
        kept: bool,
    ) -> Result<String, HandlerError>;
    async fn require_command_marks(self: &Arc<Self>, host: &str) -> Result<(), HandlerError>;
    async fn type_as_started(self: &Arc<Self>, session: &str, command: &str, text: &str);
    async fn lock_terminal_ends(self: &Arc<Self>, session: &str) -> TerminalEnds;
    async fn close_terminal(self: &Arc<Self>, session: &str, terminal: &str) -> bool;
    async fn drop_terminal(self: &Arc<Self>, terminal: &str);
    async fn reconcile_remote_terminals(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        running: &[TerminalID],
    ) -> Result<(), PartError>;
    async fn launched_terminal_running(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        terminal: &str,
    ) -> Result<bool, PartError>;
    async fn kill_terminal_runtime(
        self: &Arc<Self>,
        terminal: &str,
        signal: i32,
    ) -> Result<(), PartError>;
    async fn remove_terminal_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<(), PartError>;
    async fn remove_pty_session(self: &Arc<Self>, terminal: &str) -> Result<(), PartError>;
    async fn remove_exited_pty_session(self: &Arc<Self>, info: &ExitInfo);
    async fn session_in_terminal(&self, terminal: &str) -> String;
    async fn terminal_identity(&self, terminal: &str) -> (String, String);
    async fn screen_snapshot(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: GetScreenSnapshotMessage,
    ) -> Result<GetScreenSnapshotResultMessage, PartError>;
    async fn remove_exited_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        lifecycle: &str,
    ) -> Result<(), ptybackend::Error>;
    async fn expect_terminal(self: &Arc<Self>, terminal: &str, session: &str);
    async fn attach_terminal(
        &self,
        ctx: &CancelCtx,
        terminal: &str,
        subscriber: &str,
        options: AttachOptions,
    ) -> Result<Shown, Error>;
    async fn handle_pty_title(self: &Arc<Self>, terminal: &str, title: String);
    async fn report_terminal_title(self: &Arc<Self>, session: &str);
    fn decorate_ledger_entry_with_title(&self, entry: &mut SessionLedgerEntry);
    async fn note_terminal_focus(&self, terminal: &str);
    async fn kill_session(self: Arc<Self>, from: From<Self>, m: KillSessionMessage);
    async fn detach_session(self: &Arc<Self>, client: &Arc<WsClient>, terminal: &str);
    async fn release_pty_size(self: &Arc<Self>, client: ClientId, terminal: &str);
    async fn release_pty_sizes(self: &Arc<Self>, client: ClientId);
    async fn terminal_needs_resync(&self, terminal: &str) -> bool;
    async fn claim_pty_size(self: &Arc<Self>, client: ClientId, terminal: &str);
    async fn request_pty_size(self: &Arc<Self>, client: ClientId, terminal: &str, size: PtySize);
    async fn on_outpost(&self, terminal: &str) -> bool;
}
