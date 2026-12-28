//! The questions of a bot's workers. The bot gets each one first, and what it leaves when its turn ends goes to the user.

use std::sync::Arc;
use std::time::Duration;

use attn_asks::ask;
use attn_documents::bot::Bot;
use attn_foundation::command::HandlerError;
use attn_foundation::who::Party;
use attn_harness::chatlog::{CARD_ENTRY, Chat, HANDED_ENTRY, Input, InputState};
use attn_protocol::ChatFrom;
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, files, pausepoint};
use attn_session_monitor::{Attempt, Delivery, InputError, Placement, Stage};
use attn_store::Ask;

use crate::bots::BOT_ASK_CARDS;
use crate::prelude::*;
use attnd_base::daemon::facts::{ASK_PASSED, SESSION_CLOSED, SESSION_STATE_CHANGED};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::crew::WorkerQuestions;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const WORKER_QUESTION: &str = "worker-question";

const WORKER_ANSWER: &str = "worker-answer";

const RETRY_TIMER: &str = "workerQuestion";

pub fn register(f: &mut Features) {
    f.reactions
        .on([SESSION_STATE_CHANGED], |d, event| async move {
            if !d.policy_of(&event.subject).bot {
                return;
            }
            let settling = d.clone();
            d.life.go("settleBotsWorkerQuestions", async move {
                if let Some(bot) = settling.bot_of_session(&event.subject).await {
                    settling.settle_questions(Some(bot.id)).await;
                }
            });
        });
    f.reactions.on([SESSION_CLOSED], |d, _| async move {
        let settling = d.clone().settle_questions(None);
        d.life.go("settleWorkerQuestions", settling);
    });
    f.step(Step::SettleWorkerQuestions, |d, _| async move {
        let settling = d.clone().settle_questions(None);
        d.life.go("settleWorkerQuestions", settling);
        Ok(())
    });
}

/// What becomes of a question that its bot was offered.
pub enum Offered {
    Waits,
    After(Duration),
    Passes,
}

impl Offered {
    fn of(attempt: &Attempt) -> Offered {
        if attempt.stage == Stage::Placed {
            return Offered::Waits;
        }
        match &attempt.err {
            Some(
                InputError::HarnessStarting
                | InputError::InitialPrompt
                | InputError::BlockedByApproval,
            ) => Offered::Waits,
            err => match err.as_ref().and_then(InputError::retry_delay) {
                Some(delay) => Offered::After(delay),
                None => Offered::Passes,
            },
        }
    }
}

/// Whether the bot can still answer: its note waits, or the turn that got the note goes on.
async fn is_with_bot(chat: &Chat, note: &Input) -> Result<bool, HandlerError> {
    if note.state == InputState::STORED {
        return Ok(true);
    }
    if note.state != InputState::SENT {
        return Ok(false);
    }
    match chat.entry(&format!("{HANDED_ENTRY}{}", note.id)).await? {
        Some(entry) => Ok(chat.ends(entry.seq).await?.entries.is_empty()),
        None => Ok(false),
    }
}

#[methods]
impl Daemon {
    /// Brings the questions of the bot's workers, and the user's answers to them, as far as they can go now.
    pub fn settle_worker_questions(self: &Arc<Self>, bot: &str) {
        let settling = self.clone().settle_questions(Some(bot.into()));
        self.life.go("settleWorkerQuestions", settling);
    }

    /// Those of one bot, or of all.
    fn settle_questions(self: Arc<Self>, of: Option<String>) -> BoxFuture<()> {
        Box::pin(async move {
            if !self.role.active() {
                return;
            }
            let mut settling = self.crew.worker_questions.lock().await;
            let asks = match self.store.asks_of_workers().await {
                Ok(asks) => asks,
                Err(err) => return self.logf(&format!("bots: read the asks of workers: {err}")),
            };
            let asks = asks.into_iter();
            for asked in asks.filter(|asked| of.as_ref().is_none_or(|bot| asked.bot == *bot)) {
                let id = asked.id.clone();
                if let Err(err) = self.settle_question(&mut settling, asked).await {
                    self.logf(&format!("bots: settle the worker's ask {id}: {err}"));
                }
            }
        })
    }

    async fn settle_question(
        self: &Arc<Self>,
        settling: &mut WorkerQuestions,
        asked: Ask,
    ) -> Result<(), HandlerError> {
        let bot = self.bot_with_id(&asked.bot).await?;
        let bot = bot.filter(|_| self.bots_on());
        if asked.is_kept_from_user() {
            return match (&asked.reply, bot) {
                (Some(_), _) => Ok(()),
                (None, Some(bot)) => self.settle_held_question(settling, &bot, asked).await,
                (None, None) => self.pass_question(&asked).await.map(drop),
            };
        }
        match (&asked.reply, bot) {
            (None, Some(bot)) => self.show_worker_question(&bot, asked).await,
            (Some(reply), Some(bot)) if reply.dismissed != Some(true) && reply.reason.is_none() => {
                self.tell_bot_of_answer(settling, &bot, asked).await
            }
            _ => Ok(()),
        }
    }

    async fn settle_held_question(
        self: &Arc<Self>,
        settling: &mut WorkerQuestions,
        bot: &Bot,
        asked: Ask,
    ) -> Result<(), HandlerError> {
        let log = self.open_chat_log().await?;
        let chat = log.chat(&bot.session_id);
        let notes = format!("{WORKER_QUESTION}/{}", asked.id);
        if let Some(note) = chat.inputs_with_prefix(&notes).await?.first() {
            return match is_with_bot(&chat, note).await? {
                true => Ok(()),
                false => self.pass_to_user(bot, asked).await.map(drop),
            };
        }
        pausepoint::at(pausepoints::WORKER_QUESTION_HANDING).await;
        let shown = self.read_ask(asked.clone()).await?;
        let worker = self.worker_name(&asked).await;
        let text = ask::question_to_bot(&shown.wire, &worker);
        match self
            .offer(bot, WORKER_QUESTION, &asked, worker, &text)
            .await
        {
            Offered::Waits => Ok(()),
            Offered::After(delay) => {
                self.settle_questions_after(settling, &bot.id, delay);
                Ok(())
            }
            Offered::Passes => self.pass_to_user(bot, asked).await.map(drop),
        }
    }

    async fn worker_name(&self, asked: &Ask) -> String {
        let worker = Party::session(asked.session_id.clone()).actor();
        self.actor_name(Some(&worker)).await
    }

    async fn offer(
        self: &Arc<Self>,
        bot: &Bot,
        domain: &str,
        asked: &Ask,
        worker: String,
        text: &str,
    ) -> Offered {
        let mut note = Delivery::maintenance(domain, &asked.id, text, Placement::AtTurnBoundary);
        note.from = Some(ChatFrom {
            kind: "session".into(),
            name: worker,
            id: Some(asked.session_id.clone()),
            session: Some(asked.session_id.clone()),
        });
        let ctx = self.life.ctx();
        let attempt = self.place_delivery(ctx, &bot.session_id, &note).await;
        if attempt.stage != Stage::Placed {
            let (id, name) = (&asked.id, &bot.name);
            let why = attempt.err.as_ref().map(ToString::to_string);
            self.logf(&format!(
                "bots: {name} did not take the {domain} {id}: {}",
                why.unwrap_or_default()
            ));
        }
        Offered::of(&attempt)
    }

    async fn tell_bot_of_answer(
        self: &Arc<Self>,
        settling: &mut WorkerQuestions,
        bot: &Bot,
        asked: Ask,
    ) -> Result<(), HandlerError> {
        let log = self.open_chat_log().await?;
        let told = format!("{WORKER_ANSWER}/{}", asked.id);
        let told = log.chat(&bot.session_id).inputs_with_prefix(&told).await?;
        if !told.is_empty() {
            return Ok(());
        }
        let shown = self.read_ask(asked.clone()).await?;
        let worker = self.worker_name(&asked).await;
        let text = ask::users_answer_to_bot(&shown.wire, &worker)?;
        if let Offered::After(delay) = self.offer(bot, WORKER_ANSWER, &asked, worker, &text).await {
            self.settle_questions_after(settling, &bot.id, delay);
        }
        Ok(())
    }

    fn settle_questions_after(
        self: &Arc<Self>,
        settling: &mut WorkerQuestions,
        bot: &str,
        delay: Duration,
    ) {
        let (again, of) = (self.clone(), bot.to_string());
        let retry = self
            .life
            .after_func(&self.clock, RETRY_TIMER, delay, move || {
                again.settle_questions(Some(of))
            });
        settling.retries.insert(bot.into(), retry);
    }

    /// Brings the worker's question to the user as a card in the bot's chat. False when the user has it already, or
    /// nobody waits for its answer any more.
    pub async fn pass_to_user(
        self: &Arc<Self>,
        bot: &Bot,
        asked: Ask,
    ) -> Result<bool, HandlerError> {
        let passed = self.pass_question(&asked).await?;
        if passed {
            pausepoint::at(pausepoints::WORKER_QUESTION_PASSED).await;
            self.show_worker_question(bot, asked).await?;
        }
        Ok(passed)
    }

    async fn pass_question(self: &Arc<Self>, asked: &Ask) -> Result<bool, HandlerError> {
        let (markdown, at) = (asked.markdown.clone(), self.clock.wall());
        let parts = files::run(move |_| ask::read(&markdown, at)).await?;
        let facts = vec![Event::new(ASK_PASSED, &asked.id)];
        let due_at = ask::default_due_at(&parts);
        let passed = self.store.pass_ask(&asked.id, at, due_at, facts).await?;
        if passed {
            self.announce_committed().await;
        }
        Ok(passed)
    }

    async fn show_worker_question(
        self: &Arc<Self>,
        bot: &Bot,
        asked: Ask,
    ) -> Result<(), HandlerError> {
        let log = self.open_chat_log().await?;
        let card = format!("{CARD_ENTRY}{BOT_ASK_CARDS}{}", asked.id);
        if log.chat(&bot.session_id).entry(&card).await?.is_none() {
            let shown = self.read_ask(asked).await?;
            self.place_bot_question(bot, &shown.wire).await;
        }
        Ok(())
    }
}
