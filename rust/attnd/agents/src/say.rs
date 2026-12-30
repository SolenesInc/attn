//! What a bot sends to the person with say.

use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, SayToolArgs, Then, no_command, usage};
use attn_harness::chatlog::has_words;
use attn_protocol::SayResult;
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub const SAY: &str = "say";

const SENT: &str = "sent";

pub fn register(f: &mut Features) {
    f.catalog_legacy(SAY, Daemon::run_say);
}

#[methods]
impl Daemon {
    async fn run_say(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SayToolArgs,
    ) -> Result<Then, HandlerError> {
        if caller.launch_tool(SAY).is_none() {
            return Err(no_command(SAY).into());
        }
        if !has_words(&args.markdown) {
            return Err(usage("{markdown} is empty").into());
        }
        let chat = self.chat_of(&caller.session).await?;
        let alone = chat.send(&ctx, &caller.session, args.markdown).await?;
        if alone {
            self.show_message_sent_alone(&caller.session).await;
        }
        let outcome = SENT.into();
        Then::answer(&SayResult { outcome })
    }
}
