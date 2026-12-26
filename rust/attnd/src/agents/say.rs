//! What a bot sends to the person with say.

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use attn_foundation::command::{Caller, HandlerError, SayArgs, Then, no_command, refuse, usage};
use attn_harness::cause;
use attn_harness::chatlog::{Add, Assistant, Batch, Change, Data, NEWEST, NotRunning, has_words};
use attn_protocol::SayResult;
use attn_rt::CancelCtx;
use uuid::Uuid;

use crate::daemon::{Daemon, Features};

const SAY: &str = "say";
const SENT: &str = "sent";

pub fn register(f: &mut Features) {
    f.catalog(SAY, Daemon::run_say);
}

impl Daemon {
    async fn run_say(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SayArgs,
    ) -> Result<Then, HandlerError> {
        if caller.launch_tool(SAY).is_none() {
            return Err(no_command(SAY).into());
        }
        if !has_words(&args.markdown) {
            return Err(usage("{markdown} is empty").into());
        }
        let sent = self.send_on_run(&ctx, &caller.session, args.markdown).await;
        sent.map_err(|err| match cause::<NotRunning>(&*err) {
            Some(_) => {
                let ended = "The turn this belongs to has ended, so nothing was sent.";
                refuse("no_open_turn", ended).into()
            }
            None => err,
        })?;
        let outcome = SENT.into();
        Then::answer(&SayResult { outcome })
    }

    async fn send_on_run(
        &self,
        ctx: &CancelCtx,
        session: &str,
        text: String,
    ) -> Result<(), HandlerError> {
        self.chat_of(session).await?.hear(ctx, session).await?;
        let chat = self.open_chat_log().await?.chat(session);
        let run = chat.run_before(NEWEST).await?.ok_or(NotRunning)?;
        let now = self.clock.now().duration_since(UNIX_EPOCH);
        let said = Assistant {
            text,
            sent: true,
            at: now.unwrap_or_default().as_millis() as i64,
        };
        let add = Add {
            id: format!("say/{}", Uuid::new_v4()),
            data: Data::Assistant(said),
        };
        let batch = Batch {
            entries: vec![Change::Add(add)],
            running: Some(run.seq),
            ..Batch::default()
        };
        chat.commit(batch).await?;
        Ok(())
    }
}
