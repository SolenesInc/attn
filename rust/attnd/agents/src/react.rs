//! The emoji that a bot puts on the person's message with react.

use std::sync::Arc;

use attn_foundation::command::{
    CODE_NO_MESSAGE, Caller, HandlerError, ReactToolArgs, Then, no_command, refuse, usage,
};
use attn_garden::emoji::is_one_emoji;
use attn_harness::cause;
use attn_harness::chatlog::NoMessage;
use attn_protocol::ReactResult;
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub const REACT: &str = "react";

const REACTED: &str = "reacted";

pub fn register(f: &mut Features) {
    f.catalog_legacy(REACT, Daemon::run_react);
}

#[methods]
impl Daemon {
    async fn run_react(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: ReactToolArgs,
    ) -> Result<Then, HandlerError> {
        if caller.launch_tool(REACT).is_none() {
            return Err(no_command(REACT).into());
        }
        let emoji = args.emoji.trim();
        if !is_one_emoji(emoji) {
            return Err(usage(format!("{emoji} is not one emoji")).into());
        }
        let chat = self.chat_of(&caller.session).await?;
        let reacted = chat.react(&ctx, &caller.session, emoji.into()).await;
        reacted.map_err(|err| match cause::<NoMessage>(&*err) {
            Some(_) => refuse(CODE_NO_MESSAGE, "The user wrote no message in this turn.").into(),
            None => err,
        })?;
        let outcome = REACTED.into();
        Then::answer(&ReactResult { outcome })
    }
}
