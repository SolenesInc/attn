//! What a bot does with a question of its worker: it answers for the user, or brings the question to them.

use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_foundation::command::{
    AskAnswerToolArgs, AskPassToolArgs, Caller, CommandError, RefusalCode, Then, no_command,
};
use attn_foundation::protocol::RefusedError;
use attn_protocol::{AskAnswerCommandResult, AskPassResult, SessionID};
use attn_rt::CancelCtx;
use attn_store::Ask;

use crate::prelude::*;
use attnd_base::asks::ASK_GONE;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const ASK_ANSWER: &str = "ask_answer";

const ASK_PASS: &str = "ask_pass";

pub fn register(f: &mut Features) {
    f.catalog(ASK_ANSWER, Daemon::run_answer_worker);
    f.catalog(ASK_PASS, Daemon::run_pass_worker);
}

#[methods]
impl Daemon {
    async fn run_answer_worker(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AskAnswerToolArgs,
    ) -> Result<Then, CommandError> {
        let (bot, asked) = self
            .workers_question(&caller, ASK_ANSWER, &args.ask)
            .await?;
        let (answer, reason) = (args.answer.trim(), args.reason.trim());
        if answer.is_empty() {
            return Err(CommandError::usage("{answer} is empty"));
        }
        if reason.is_empty() {
            return Err(CommandError::usage("{reason} is empty"));
        }
        let id = asked.id.clone();
        self.answer_worker(&caller.profile, &bot, asked, answer, reason)
            .await?;
        Then::answer(&AskAnswerCommandResult { id })
    }

    async fn run_pass_worker(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AskPassToolArgs,
    ) -> Result<Then, CommandError> {
        let (bot, asked) = self.workers_question(&caller, ASK_PASS, &args.ask).await?;
        let id = asked.id.clone();
        #[expect(
            clippy::disallowed_methods,
            reason = "calls legacy interface CrewInterface::pass_on"
        )]
        self.pass_on(&SessionID::new(&caller.session), &bot, asked)
            .await
            .map_err(|err| CommandError::from_legacy("pass worker question", err))?;
        Then::answer(&AskPassResult { id })
    }

    /// The open question of a worker that the caller hears of: a routine's chat of the workers it started, and a bot's own
    /// chat of all.
    async fn workers_question(
        &self,
        caller: &Caller,
        command: &str,
        id: &str,
    ) -> Result<(Bot, Ask), CommandError> {
        let bot = match caller.launch_tool(command) {
            Some(_) => self.bot_running(&caller.session).await,
            None => None,
        };
        let bot = bot.ok_or_else(|| no_command(command))?;
        let id = id.trim();
        if id.is_empty() {
            return Err(CommandError::usage("{ask} is required"));
        }
        let stored = self.store.for_profile(&caller.profile).get_ask(id).await;
        let mut asked = stored.ok().filter(|asked| asked.bot == bot.id);
        if caller.session != bot.session_id
            && let Some(of_bot) = &asked
            && self
                .chat_above_worker(of_bot.session_id.as_str())
                .await
                .as_ref()
                .map(SessionID::as_str)
                != Some(caller.session.as_str())
        {
            asked = None;
        }
        let Some(asked) = asked else {
            let refusal = format!("{id} is not an open question of one of your workers");
            return Err(RefusedError::new(RefusalCode::WrongState.as_str(), refusal).into());
        };
        match asked.reply {
            Some(_) => Err(CommandError::refuse(RefusalCode::AskNotOpen, ASK_GONE)),
            None => Ok((bot, asked)),
        }
    }
}
