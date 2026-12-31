//! What a bot does with a question of its worker: it answers for the user, or brings the question to them.

use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_foundation::command::{
    AskAnswerToolArgs, AskPassToolArgs, Caller, HandlerError, Then, no_command, refuse, usage,
};
use attn_foundation::protocol::RefusedError;
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{AskAnswerCommandResult, AskPassResult, SessionID};
use attn_rt::CancelCtx;
use attn_store::Ask;

use crate::prelude::*;
use attnd_base::asks::ASK_GONE;
use attnd_base::asks::answering::AnswerError;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const ASK_ANSWER: &str = "ask_answer";

const ASK_PASS: &str = "ask_pass";

const NOT_OPEN: &str = "ask_not_open";

pub fn register(f: &mut Features) {
    f.catalog_legacy(ASK_ANSWER, Daemon::run_answer_worker);
    f.catalog_legacy(ASK_PASS, Daemon::run_pass_worker);
}

#[methods]
impl Daemon {
    async fn run_answer_worker(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AskAnswerToolArgs,
    ) -> Result<Then, HandlerError> {
        let (bot, asked) = self
            .workers_question(&caller, ASK_ANSWER, &args.ask)
            .await?;
        let (answer, reason) = (args.answer.trim(), args.reason.trim());
        if answer.is_empty() {
            return Err(usage("{answer} is empty").into());
        }
        if reason.is_empty() {
            return Err(usage("{reason} is empty").into());
        }
        let id = asked.id.clone();
        let answered = self
            .answer_worker(&caller.profile, &bot, asked, answer, reason)
            .await;
        match answered {
            Ok(()) => Then::answer(&AskAnswerCommandResult { id }),
            Err(AnswerError::Gone) => Err(refuse(NOT_OPEN, ASK_GONE).into()),
            Err(AnswerError::Invalid(why)) => Err(usage(why).into()),
            Err(AnswerError::Failed(err)) => Err(err),
        }
    }

    async fn run_pass_worker(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AskPassToolArgs,
    ) -> Result<Then, HandlerError> {
        let (bot, asked) = self.workers_question(&caller, ASK_PASS, &args.ask).await?;
        let id = asked.id.clone();
        self.pass_on(&SessionID::new(&caller.session), &bot, asked)
            .await?;
        Then::answer(&AskPassResult { id })
    }

    /// The open question of a worker that the caller hears of: a routine's chat of the workers it started, and a bot's own
    /// chat of all.
    async fn workers_question(
        &self,
        caller: &Caller,
        command: &str,
        id: &str,
    ) -> Result<(Bot, Ask), HandlerError> {
        let bot = match caller.launch_tool(command) {
            Some(_) => self.bot_running(&caller.session).await,
            None => None,
        };
        let bot = bot.ok_or_else(|| no_command(command))?;
        let id = id.trim();
        if id.is_empty() {
            return Err(usage("{ask} is required").into());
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
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
        };
        match asked.reply {
            Some(_) => Err(refuse(NOT_OPEN, ASK_GONE).into()),
            None => Ok((bot, asked)),
        }
    }
}
