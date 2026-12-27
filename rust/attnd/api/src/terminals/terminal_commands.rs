use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_rt::{CancelCtx, CtxError};

use crate::prelude::*;
use attnd_base::terminals::terminal_commands::{
    FIRST_PROMPT_RECEIPT, FIRST_PROMPT_TRIPWIRE, refusal,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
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
            (Some(CtxError::DeadlineExceeded), _) => Err(refusal(
                "limit",
                format!(
                    "first prompt wait exceeded limit=30s; {FIRST_PROMPT_RECEIPT}. Terminal {session} stays open; nothing was typed. Use `{{attn terminal send {session}}}` to continue"
                ),
            )),
            (_, Err(err)) => {
                Err(format!("opened terminal {session}, but command was not typed: {err}").into())
            }
            (Some(err), Ok(())) => Err(err.into()),
            (None, Ok(())) => Ok(()),
        }
    }
}
