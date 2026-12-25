//! What agents and attn itself do with a shell's terminal: type into it, read it, and wait for its prompt.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{HandlerError, refuse};
use attn_protocol::{
    TerminalReadTextMessage, TerminalText, TerminalWaitBlockMessage, TerminalWaitResult,
    TerminalWriteMessage,
};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, CtxError};

use crate::daemon::{Daemon, Nothing};

const FIRST_PROMPT_TRIPWIRE: Duration = Duration::from_secs(30);
const FIRST_PROMPT_RECEIPT: &str = "first prompt measured at 9-176 ms across fish, zsh and bash";
/// A shell turns bracketed paste on after its first prompt mark, once its prompt is drawn: 44 ms later behind a
/// starship prompt in attn's checkout (slowest of 15 runs, 2026-11-27). Starship gives a slow prompt module up to 500 ms.
const BRACKETED_PASTE_GRACE: Duration = Duration::from_secs(2);
const BRACKETED_PASTE_GRACE_TIMER: &str = "bracketed-paste-grace";

/// The text as the keys that type it.
pub fn typed_shell_input(text: &str, reads_pastes: bool) -> String {
    let kept = text.chars();
    let kept = kept.filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
    if reads_pastes {
        return format!("\x1b[200~{}\x1b[201~", kept.collect::<String>());
    }
    let mut typed = String::with_capacity(text.len());
    for c in kept {
        if matches!(c, '\n' | '\t') {
            typed.push('\x16');
        }
        typed.push(c);
    }
    typed
}

impl Daemon {
    /// Runs `write` once the shell drew its first prompt.
    pub async fn at_first_prompt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        session: &str,
        write: impl AsyncFnOnce(&CancelCtx) -> Result<(), HandlerError>,
    ) -> Result<(), HandlerError> {
        let (ctx, _limit) = ctx.with_timeout(FIRST_PROMPT_TRIPWIRE);
        let mut done = self.wait_for_first_prompt(&ctx, terminal).await;
        if done.is_ok() && ctx.err().is_none() {
            done = write(&ctx).await;
        }
        match (ctx.err(), done) {
            (Some(CtxError::DeadlineExceeded), _) => Err(refuse(
                "limit",
                format!(
                    "first prompt wait exceeded limit=30s; {FIRST_PROMPT_RECEIPT}. Terminal {session} stays open; nothing was typed. Use `{{attn terminal send {session}}}` to continue"
                ),
            )
            .into()),
            (_, Err(err)) => {
                Err(format!("opened terminal {session}, but command was not typed: {err}").into())
            }
            (Some(err), Ok(())) => Err(err.into()),
            (None, Ok(())) => Ok(()),
        }
    }

    async fn wait_for_first_prompt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<(), HandlerError> {
        let wait = TerminalWaitBlockMessage {
            terminal_id: terminal.into(),
            until: "prompt".into(),
            first_prompt: Some(true),
            ..TerminalWaitBlockMessage::new()
        };
        let waited: Result<TerminalWaitResult, PartError> = self.call(ctx, wait).await;
        match waited {
            Ok(result) if result.exited == Some(true) => Err(format!(
                "terminal {terminal} exited before its first prompt (exit code {})",
                result.exit_code.unwrap_or_default()
            )
            .into()),
            _ if ctx.err() == Some(CtxError::DeadlineExceeded) => Err(format!("first prompt wait exceeded limit=30s; {FIRST_PROMPT_RECEIPT}; terminal {terminal}: nothing was typed").into()),
            Ok(_) => Ok(()),
            Err(err) => Err(err),
        }
    }

    pub async fn shell_reads_pastes(self: &Arc<Self>, ctx: &CancelCtx, terminal: &str) -> bool {
        let grace = self.answering_within(ctx, BRACKETED_PASTE_GRACE_TIMER, BRACKETED_PASTE_GRACE);
        let wait = TerminalWaitBlockMessage {
            terminal_id: terminal.into(),
            until: "bracketed_paste".into(),
            ..TerminalWaitBlockMessage::new()
        };
        let waited: Result<TerminalWaitResult, _> = self.call(&grace.ctx, wait).await;
        waited.is_ok_and(|result| result.exited != Some(true))
    }

    pub async fn read_terminal_screen(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<TerminalText, PartError> {
        let read = TerminalReadTextMessage {
            terminal_id: terminal.into(),
            mode: "screen".into(),
            ..TerminalReadTextMessage::new()
        };
        self.call(ctx, read).await
    }

    pub async fn write_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        data: String,
    ) -> Result<(), PartError> {
        let write = TerminalWriteMessage {
            terminal_id: terminal.into(),
            data,
            source: "agent".into(),
            ..TerminalWriteMessage::new()
        };
        let written: Result<Nothing, _> = self.call(ctx, write).await;
        written.map(drop)
    }
}
