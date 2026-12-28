//! A question that the chat's agent answers beside the conversation. Neither the chat nor the agent's session keeps any
//! of it, so a daemon that restarts has forgotten it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use attn_harness::Error;
use attn_harness::chatlog::Leaving;
use attn_harness::harness::NoteOf;
use attn_rt::{CancelCtx, random};
use parking_lot::Mutex as ShortMutex;
use tokio::sync::{Notify, oneshot};

use super::catchup::catch_up;
use super::harness::for_the_person;
use super::{Chat, Harness};

pub(super) const NEWER_QUESTION: &str = "another summary was asked for";
pub(super) const GOT_MESSAGE: &str = "the chat got a message before the summary was written";
pub(super) const STOPPED: &str = "the chat was stopped before the summary was written";
const AGENT_ENDED: &str = "the agent ended before it wrote the summary";
const CLOSED: &str = "the chat closed before the summary was written";
const WORKING: &str = "the chat is working: ask for a summary once it has answered";

/// How much of a message names it in a question.
const NAMED_BY_CHARS: usize = 120;

const NOTE_RULES: &str = include_str!("note_question.txt");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub text: String,
}

struct Asked {
    question: Question,
    /// The agent that has the question.
    agent: Option<String>,
    answer: oneshot::Sender<Result<String, String>>,
}

/// The one question that waits for its answer.
#[derive(Default)]
pub(super) struct Beside {
    asked: ShortMutex<Option<Asked>>,
    changes: AtomicU64,
    pub(super) changed: Notify,
}

impl Beside {
    fn ask(&self, text: String) -> oneshot::Receiver<Result<String, String>> {
        let (answer, answered) = oneshot::channel();
        self.drop_question(NEWER_QUESTION);
        *self.asked.lock() = Some(Asked {
            question: Question {
                id: random::hex(4),
                text,
            },
            agent: None,
            answer,
        });
        self.tell();
        answered
    }

    fn tell(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_one();
    }

    /// How often a question came or was dropped.
    pub(super) fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    pub(super) fn awaits(&self, id: &str) -> bool {
        let asked = self.asked.lock();
        asked.as_ref().is_some_and(|asked| asked.question.id == id)
    }

    /// The question, while no agent has it.
    pub(super) fn unsent(&self) -> Option<Question> {
        let asked = self.asked.lock();
        let unsent = asked.as_ref().filter(|asked| asked.agent.is_none());
        unsent.map(|asked| asked.question.clone())
    }

    pub(super) fn sent(&self, id: &str, agent: &str) {
        let mut asked = self.asked.lock();
        if let Some(asked) = asked.as_mut().filter(|asked| asked.question.id == id) {
            asked.agent = Some(agent.into());
        }
    }

    pub(super) fn answer(&self, id: &str, answer: Result<String, String>) {
        let asked = self.asked.lock().take_if(|asked| asked.question.id == id);
        if let Some(asked) = asked {
            let _ = asked.answer.send(answer);
        }
    }

    pub(super) fn drop_question(&self, why: &str) {
        let asked = self.asked.lock().take();
        if let Some(asked) = asked {
            let _ = asked.answer.send(Err(why.into()));
            self.tell();
        }
    }

    /// Whether the question waits for the agent after one that ended. An agent that attn did not end would end again.
    pub(super) fn outlives(&self, agent: &str, ended_by_attn: bool) -> bool {
        let holds = |asked: &Asked| match &asked.agent {
            Some(has) => has != agent,
            None => ended_by_attn,
        };
        let waits = self.asked.lock().as_ref().map(holds);
        if waits == Some(false) {
            self.drop_question(AGENT_ENDED);
        }
        waits.unwrap_or_default()
    }
}

impl Chat {
    /// Starts an agent for the question when none runs, or gives up on the question.
    pub(super) async fn serve_question(self: &Arc<Self>, ctx: &CancelCtx) {
        if let Err(err) = self.serve(ctx).await {
            self.beside.drop_question(&err.to_string());
        } else if !self.has_agent().await {
            self.beside.drop_question(AGENT_ENDED);
        }
    }

    async fn ask_for_note(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        back_to: i64,
    ) -> Result<oneshot::Receiver<Result<String, String>>, Error> {
        if self.run_working(ctx).await? || !self.log.stored().await?.is_empty() {
            return Err(WORKING.into());
        }
        let question = note_question(&self.log.leaving(back_to).await.map_err(for_the_person)?);
        let unseen = match self.log.head().await?.owed {
            Some(owed) => catch_up(&self.log, owed, false).await?,
            None => String::new(),
        };
        let question = [unseen, question].join("\n\n").trim_start().into();
        let answered = self.beside.ask(question);
        self.serve_question(ctx).await;
        Ok(answered)
    }
}

impl Harness {
    pub async fn note(&self, ctx: &CancelCtx, session: &str, of: NoteOf) -> Result<String, Error> {
        let chat = self.held_chat(session).await?;
        if !self.def().answers_beside {
            let name = &self.def().harness.display_name;
            return Err(format!("a {name} chat writes no summary").into());
        }
        let back_to = self.note_point(&chat, of).await?;
        let asking = ctx.clone();
        let asked = self.to_the_end(|_| async move { chat.ask_for_note(&asking, back_to).await });
        let answered = ctx.wait(asked.await?).await?;
        Ok(answered.unwrap_or_else(|_| Err(CLOSED.into()))?)
    }
}

fn note_question(leaving: &Leaving) -> String {
    let Leaving { messages, first } = leaving;
    let last = match messages {
        1 => "my last message".into(),
        messages => format!("my last {messages} messages"),
    };
    let first = first.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = match first.char_indices().nth(NAMED_BY_CHARS) {
        Some((end, _)) => format!("{}…", &first[..end]),
        None => first,
    };
    let from = match first.is_empty() {
        true => String::new(),
        false => format!(", from the one that begins \"{first}\" to now"),
    };
    format!("Write a handover note about {last} and your work on them{from}. {NOTE_RULES}")
        .trim_end()
        .into()
}
