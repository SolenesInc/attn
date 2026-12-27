//! What analytics counts of the texts of a run in a bot's own chat.

use std::time::{SystemTime, UNIX_EPOCH};

use attn_foundation::setting;
use attn_harness::Error;
use attn_harness::chatlog::{Chat, Data, NEWEST, has_words};
use attn_session_monitor::{RUN_END_CLOSED, Run};
use serde::Serialize;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const PAGE: i64 = 64;

#[derive(Default, Serialize)]
pub struct BotChatProps {
    shows: String,
    texts: i64,
    hidden: i64,
    sent: i64,
}

impl BotChatProps {
    fn under(mut self, value: &str) -> BotChatProps {
        for shows in [value, setting::BOT_CHAT_SHOWS_ALL] {
            if self.shows.is_empty() {
                self.shows = shows.into();
            }
        }
        self
    }
}

fn unix_millis(at: Option<SystemTime>) -> i64 {
    let since = at.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    since.map_or(i64::MIN, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// Counts the texts of every turn that the chat ended during the run, and of the turn that a close cut off.
async fn bot_chat_texts(chat: &Chat, run: &Run) -> Result<BotChatProps, Error> {
    let (began, ended) = (unix_millis(run.started_at), unix_millis(run.ended_at));
    let mut texts = chat.open_texts().await?;
    let mut props = BotChatProps::default();
    let mut counts = run.ended == RUN_END_CLOSED;
    let mut before = NEWEST;
    loop {
        let page = chat.page(before, PAGE).await?.entries;
        for entry in page.iter().rev() {
            match &*entry.data {
                Data::End(end) => {
                    if end.at < began {
                        return Ok(props.under(&texts.value));
                    }
                    texts = chat.texts_until(entry).await?;
                    counts = end.at <= ended;
                    if counts && props.shows.is_empty() {
                        props.shows.clone_from(&texts.value);
                    }
                }
                Data::Assistant(said) if counts && has_words(&said.text) => {
                    props.texts += 1;
                    props.sent += i64::from(said.sent);
                    props.hidden += i64::from(!texts.message(entry));
                }
                _ => {}
            }
        }
        match page.first() {
            Some(oldest) if page.len() as i64 == PAGE => before = oldest.seq,
            _ => return Ok(props.under(&texts.value)),
        }
    }
}

#[methods]
impl Daemon {
    pub(super) async fn bot_chat_props(&self, session: &str, run: &Run) -> Option<BotChatProps> {
        if !self.policy_of(session).bot {
            return None;
        }
        let chat = self.open_chat_log().await.ok()?.chat(session);
        let counted = bot_chat_texts(&chat, run).await;
        counted
            .inspect_err(|err| {
                self.logf(&format!(
                    "analytics: count the texts of the bot chat {session}: {err}"
                ));
            })
            .ok()
    }
}
