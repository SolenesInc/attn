//! What bots write to each other. Each message wakes its reader as a note in the reader's chat, and both chats show the
//! exchange as a line.

use std::sync::Arc;
use std::time::Duration;

use attn_documents::bot::Bot;
use attn_foundation::command::{BotMsgToolArgs, Caller, HandlerError, Then, no_command};
use attn_foundation::protocol::RefusedError;
use attn_foundation::shortid;
use attn_harness::chatlog::{
    CONTINUING_INPUT, Chat, Data, Entry, HANDED_ENTRY, Input, InputState, NEWEST,
};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{BotExchange, BotExchangeMessage, BotMsgResult, ChatFrom, SessionID};
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use attn_store::BotMessage;
use attn_transcript::prompts::render_text;
use serde_json::json;

use crate::bots::BOT_EXCHANGE_SCREEN;
use crate::prelude::*;
use crate::routine_cards::BotCard;
use crate::worker_questions::Offered;
use attnd_base::agents::agent_msg::{DEDUPE_WINDOW, RATE_WINDOW, content_refusal, pace_refusal};
use attnd_base::crew::filled;
use attnd_base::daemon::facts::{BOT_CHANGED, SESSION_STATE_CHANGED};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::crew::NoteRetries;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const BOT_MSG: &str = "bot_msg";

const BOT_MESSAGE: &str = "bot-message";

const BOT_NOT_STARTED: &str = "bot-not-started";

const EXCHANGE_CARDS: &str = "exchange/";

const RETRY_TIMER: &str = "botMessage";

pub fn register(f: &mut Features) {
    f.catalog_legacy(BOT_MSG, Daemon::run_bot_msg);
    f.reactions
        .on([SESSION_STATE_CHANGED], |d, event| async move {
            if !d.policy_of(&event.subject).bot {
                return;
            }
            let settling = d.clone();
            d.life.go("settleMessagesOfBot", async move {
                if let Some(bot) = settling.bot_of_session(&event.subject).await {
                    settling.settle_bot_messages(Some(bot.id)).await;
                }
            });
        });
    f.step(Step::SettleBotMessages, |d, _| async move {
        let settling = d.clone().settle_bot_messages(None);
        d.life.go("settleBotMessages", settling);
        Ok(())
    });
}

/// How far a message has come in the chat of its reader.
enum Reached {
    /// The chat has no note of it, or gave the note back.
    Unoffered,
    InChat,
    /// The reader's agent did not start for it.
    NotStarted(String),
    Read,
}

fn note_id(message: &BotMessage, offer: usize) -> String {
    format!("{BOT_MESSAGE}/{}/{offer}", message.id)
}

fn refused(why: impl Into<String>) -> HandlerError {
    RefusedError::new(REFUSAL_WRONG_STATE, why).into()
}

/// The turn that goes on in the chat, or nothing between turns.
async fn open_turn(chat: &Chat) -> Result<String, HandlerError> {
    let Some(start) = chat.run_before(NEWEST).await? else {
        return Ok(String::new());
    };
    Ok(match chat.last_end().await? > start.seq {
        true => String::new(),
        false => start.id,
    })
}

/// The first end after the chat's agent took the note.
async fn end_after(chat: &Chat, note: &Input) -> Result<Option<Entry>, HandlerError> {
    let handed = chat.entry(&format!("{HANDED_ENTRY}{}", note.id)).await?;
    let Some(handed) = handed else {
        return Ok(None);
    };
    Ok(chat.ends(handed.seq).await?.entries.into_iter().next())
}

/// The newest note of the message in its reader's chat, and how many attn offered. After a start that failed, the
/// person's Retry sends a copy of the note, which stands for it.
async fn newest_note(
    chat: &Chat,
    message: &BotMessage,
) -> Result<(usize, Option<Input>), HandlerError> {
    let offers = format!("{BOT_MESSAGE}/{}/", message.id);
    let offered = chat.inputs_with_prefix(&offers).await?;
    let count = offered.len();
    let newest = note_id(message, count);
    let mut newest = offered.into_iter().find(|note| *note.id == *newest);
    while let Some(note) = newest
        .as_ref()
        .filter(|note| note.state == InputState::UNSENT)
    {
        let Some(end) = end_after(chat, note).await? else {
            break;
        };
        let copies = format!("{CONTINUING_INPUT}{}", end.id);
        let copies = chat.inputs_with_prefix(&copies).await?;
        let Some(copy) = copies.into_iter().find(|copy| copy.text == note.text) else {
            break;
        };
        newest = Some(copy);
    }
    Ok((count, newest))
}

async fn reached(chat: &Chat, note: Option<&Input>) -> Result<Reached, HandlerError> {
    let Some(note) = note.filter(|note| note.state != InputState::WITHDRAWN) else {
        return Ok(Reached::Unoffered);
    };
    if note.state == InputState::STORED {
        return Ok(Reached::InChat);
    }
    let end = end_after(chat, note).await?;
    let end = end.as_ref().and_then(|entry| match &*entry.data {
        Data::End(end) => Some(end),
        _ => None,
    });
    Ok(match (end, note.state == InputState::UNSENT) {
        (Some(end), true) => Reached::NotStarted(end.said().to_string()),
        (Some(_), false) => Reached::Read,
        (None, _) => Reached::InChat,
    })
}

fn bot_source(bot: &str, name: &str, session: Option<SessionID>) -> ChatFrom {
    ChatFrom {
        kind: attn_protocol::ChatFromKind::from_wire("bot"),
        name: name.into(),
        id: Some(bot.into()),
        session,
    }
}

/// One fact for each change, because both chats of an exchange show it whole.
fn changed(message: &BotMessage) -> Vec<Event> {
    vec![Event::new(BOT_CHANGED, &message.to)]
}

/// The first of several exchanges that a bot began in the same turn and that want an answer.
fn group_of(exchange: &[BotMessage], read: &[Vec<BotMessage>]) -> Option<String> {
    let first = &exchange[0];
    if first.turn.is_empty() || !first.answer_wanted {
        return None;
    }
    let of_turn = |other: &&BotMessage| {
        (&other.from, &other.turn) == (&first.from, &first.turn) && other.answer_wanted
    };
    let mut group = read.iter().map(|other| &other[0]).filter(of_turn);
    let begins = group.next()?;
    group.next().map(|_| begins.id.clone())
}

fn exchange_wire(exchange: &[BotMessage]) -> BotExchange {
    let first = &exchange[0];
    let messages = exchange.iter().map(|message| BotExchangeMessage {
        id: message.id.clone(),
        from: message.from.clone(),
        text: message.text.clone(),
        answer_wanted: message.answer_wanted,
        sent_at: message.sent_at.clone(),
        error: filled(&message.not_started),
    });
    BotExchange {
        id: first.id.clone(),
        from: first.from.clone(),
        from_name: first.from_name.clone(),
        to: first.to.clone(),
        to_name: first.to_name.clone(),
        group: None,
        messages: messages.collect(),
        ask: None,
    }
}

#[methods]
impl Daemon {
    async fn run_bot_msg(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotMsgToolArgs,
    ) -> Result<Then, HandlerError> {
        let writer = match caller.launch_tool(BOT_MSG) {
            Some(_) => self.bot_of_session(&caller.session).await,
            None => None,
        };
        let writer = writer.ok_or_else(|| no_command(BOT_MSG))?;
        let profile = writer.profile_id.clone();
        let reader = self.bot_named(&profile, &args.bot).await?;
        if reader.id == writer.id {
            let why = format!("You are {}. Write to another bot.", writer.name);
            return Err(refused(why));
        }
        let text = args.text.trim();
        if let Some(why) = content_refusal(text) {
            return Err(refused(why));
        }
        let followed = match args.re.trim() {
            "" => None,
            re => Some(self.message_between(&writer, &reader, re).await?),
        };
        let now = self.clock.wall();
        let counts = self
            .store
            .count_bot_messages(
                &writer.id,
                &reader.id,
                text,
                now - DEDUPE_WINDOW,
                now - RATE_WINDOW,
            )
            .await?;
        if let Some(why) = pace_refusal("bot", counts.is_repeated, counts.sent) {
            return Err(refused(why));
        }
        let id = shortid::new("bm-");
        let answers = followed
            .as_ref()
            .is_some_and(|followed| followed.from == reader.id && followed.answer_wanted);
        let chat = self.open_chat_log().await?.chat(&writer.session_id);
        let message = BotMessage {
            exchange: followed.map_or_else(|| id.clone(), |followed| followed.exchange),
            id: id.clone(),
            profile_id: profile,
            from: writer.id.clone(),
            from_name: writer.name.clone(),
            to: reader.id,
            to_name: reader.name,
            text: text.into(),
            answer_wanted: !answers && !args.no_answer,
            turn: open_turn(&chat).await?,
            ..BotMessage::default()
        };
        let between_turns = message.turn.is_empty();
        let facts = changed(&message);
        self.store.add_bot_message(message, now, facts).await?;
        self.announce_committed().await;
        if between_turns {
            self.place_exchange_lines(&writer).await;
        }
        let settling = self.clone().settle_bot_messages(Some(writer.id));
        self.life.go("settleBotMessages", settling);
        Then::answer(&BotMsgResult { id })
    }

    async fn message_between(
        &self,
        writer: &Bot,
        reader: &Bot,
        id: &str,
    ) -> Result<BotMessage, HandlerError> {
        let found = self.store.bot_message(id).await?;
        let found = found.filter(|found| {
            let bots = [&found.from, &found.to];
            bots.contains(&&writer.id) && bots.contains(&&reader.id)
        });
        found.ok_or_else(|| {
            refused(format!(
                "Message {id} is not between you and {}. Pass the id of a message that is, or leave out re.",
                reader.name
            ))
        })
    }

    /// Brings the unread messages that the bot wrote or has to read as far as they can go now, or those of every bot.
    fn settle_bot_messages(self: Arc<Self>, of: Option<String>) -> BoxFuture<()> {
        Box::pin(async move {
            if !self.role.active() || !self.bots_on() {
                return;
            }
            let mut settling = self.crew.bot_messages.lock().await;
            let unread = match self.store.unread_bot_messages().await {
                Ok(unread) => unread,
                Err(err) => {
                    return self.logf(&format!("bots: read the messages between bots: {err}"));
                }
            };
            let concerns = |message: &BotMessage| {
                of.as_ref()
                    .is_none_or(|bot| message.from == *bot || message.to == *bot)
            };
            for message in unread.into_iter().filter(concerns) {
                if let Err(err) = self.settle_bot_message(&mut settling, &message).await {
                    self.logf(&format!("bots: settle the message {}: {err}", message.id));
                }
            }
        })
    }

    async fn settle_bot_message(
        self: &Arc<Self>,
        settling: &mut NoteRetries,
        message: &BotMessage,
    ) -> Result<(), HandlerError> {
        let Some(reader) = self.bot_with_id(&message.to).await? else {
            return Ok(());
        };
        let chat = self.open_chat_log().await?.chat(&reader.session_id);
        let (offered, newest) = newest_note(&chat, message).await?;
        let why = match reached(&chat, newest.as_ref()).await? {
            Reached::InChat => return Ok(()),
            Reached::Read => {
                let (now, facts) = (self.clock.wall(), changed(message));
                self.store.bot_message_read(&message.id, now, facts).await?;
                self.announce_committed().await;
                return Ok(());
            }
            Reached::NotStarted(why) => why,
            Reached::Unoffered => message.not_started.clone(),
        };
        if !why.is_empty() {
            self.tell_of_unread_message(settling, message, &reader, &why)
                .await?;
            let head = chat.head().await?;
            if head.waits_after_failure || head.open_journal().is_none() {
                return Ok(());
            }
        }
        self.hand_bot_message(settling, message, &reader, offered + 1)
            .await
    }

    async fn hand_bot_message(
        self: &Arc<Self>,
        settling: &mut NoteRetries,
        message: &BotMessage,
        reader: &Bot,
        offer: usize,
    ) -> Result<(), HandlerError> {
        self.place_exchange_line(reader, message).await?;
        pausepoint::at(pausepoints::BOT_MESSAGE_HANDING).await;
        let answer = if message.answer_wanted {
            "wanted"
        } else {
            "not needed"
        };
        let text = render_text(
            "bot-message",
            "message",
            &[
                ("from", &message.from_name),
                ("message", &message.id),
                ("answer", answer),
                ("text", &message.text),
            ],
        );
        let writer = self.bot_with_id(&message.from).await?;
        let session = writer.map(|writer| SessionID::new(writer.session_id));
        let from = bot_source(&message.from, &message.from_name, session);
        let id = format!("{}/{offer}", message.id);
        let reader_session = SessionID::new(&reader.session_id);
        let offer = self.offer(&reader_session, BOT_MESSAGE, &id, from, &text);
        match offer.await {
            Offered::Waits => Ok(()),
            Offered::After(delay) => {
                self.settle_bot_messages_after(settling, &reader.id, delay);
                Ok(())
            }
            Offered::Passes(why) => {
                self.tell_of_unread_message(settling, message, reader, &why)
                    .await
            }
        }
    }

    /// Saves why the reader has not started, and tells the writer once.
    async fn tell_of_unread_message(
        self: &Arc<Self>,
        settling: &mut NoteRetries,
        message: &BotMessage,
        reader: &Bot,
        why: &str,
    ) -> Result<(), HandlerError> {
        let facts = changed(message);
        let store = &self.store;
        if store
            .bot_message_not_started(&message.id, why, facts)
            .await?
        {
            self.announce_committed().await;
        }
        let Some(writer) = self.bot_with_id(&message.from).await? else {
            return Ok(());
        };
        let chat = self.open_chat_log().await?.chat(&writer.session_id);
        let told = format!("{BOT_NOT_STARTED}/{}", message.id);
        if !chat.inputs_with_prefix(&told).await?.is_empty() {
            return Ok(());
        }
        self.place_exchange_line(&writer, message).await?;
        let text = render_text(
            "bot-message",
            "not-started",
            &[
                ("bot", &reader.name),
                ("message", &message.id),
                ("why", why),
            ],
        );
        let from = bot_source(
            &reader.id,
            &reader.name,
            Some(SessionID::new(&reader.session_id)),
        );
        let (chat, id) = (SessionID::new(&writer.session_id), &message.id);
        let offer = self.offer(&chat, BOT_NOT_STARTED, id, from, &text);
        if let Offered::After(delay) = offer.await {
            self.settle_bot_messages_after(settling, &writer.id, delay);
        }
        Ok(())
    }

    fn settle_bot_messages_after(
        self: &Arc<Self>,
        settling: &mut NoteRetries,
        bot: &str,
        delay: Duration,
    ) {
        let (again, of) = (self.clone(), bot.to_string());
        let retry = self
            .life
            .after_func(&self.clock, RETRY_TIMER, delay, move || {
                again.settle_bot_messages(Some(of))
            });
        settling.retries.insert(bot.into(), retry);
    }

    /// Shows the exchanges that the bot began in its own chat, under what it said in the turn that began them.
    pub(super) async fn place_exchange_lines(self: &Arc<Self>, bot: &Bot) {
        let placed = async {
            for first in self.store.unplaced_bot_messages(&bot.id).await? {
                self.place_exchange_line(bot, &first).await?;
                self.store.bot_message_placed(&first.id).await?;
            }
            Ok::<_, HandlerError>(())
        };
        if let Err(err) = placed.await {
            let id = &bot.id;
            self.logf(&format!("bots: place the lines of messages of {id}: {err}"));
        }
    }

    /// Places the line of the message's exchange in the chat of one of its two bots, unless it is there.
    async fn place_exchange_line(
        self: &Arc<Self>,
        bot: &Bot,
        message: &BotMessage,
    ) -> Result<(), HandlerError> {
        let first = match message.id == message.exchange {
            true => Some(message.clone()),
            false => self.store.bot_message(&message.exchange).await?,
        };
        let Some(first) = first else {
            return Ok(());
        };
        let (line, text) = match (first.from == bot.id, first.answer_wanted) {
            (true, true) => {
                let line = self.store.first_begun_with(&first).await?;
                let ids = std::slice::from_ref(&line);
                let asked = self.store.bot_exchanges(&first.profile_id, ids).await?;
                let text = match asked.len() {
                    0 | 1 => format!("Asked {}", first.to_name),
                    several => format!("Asked {several} bots"),
                };
                (line, text)
            }
            (true, false) => (first.id, format!("Told {}", first.to_name)),
            (false, true) => (first.id, format!("{} asked", first.from_name)),
            (false, false) => (first.id, format!("{} wrote", first.from_name)),
        };
        let card = BotCard {
            screen: BOT_EXCHANGE_SCREEN,
            key: format!("{EXCHANGE_CARDS}{line}"),
            subject: json!({"exchange": line, "session": bot.session_id}),
            text,
            by_agent: false,
        };
        self.place_bot_card(bot, card).await
    }

    /// Ties an ask of the bot to the messages that the turn which opened it got.
    pub(super) async fn asked_about_messages(&self, bot: &Bot, ask: &str) {
        let tied = async {
            let chat = self.open_chat_log().await?.chat(&bot.session_id);
            for message in self.store.unread_bot_messages().await? {
                if message.to != bot.id {
                    continue;
                }
                let (_, newest) = newest_note(&chat, &message).await?;
                if newest.is_none_or(|note| note.state != InputState::SENT) {
                    continue;
                }
                let facts = changed(&message);
                self.store
                    .bot_message_asked_about(&message.id, ask, facts)
                    .await?;
            }
            self.announce_committed().await;
            Ok::<_, HandlerError>(())
        };
        if let Err(err) = tied.await {
            self.logf(&format!("bots: tie the ask {ask} to messages: {err}"));
        }
    }

    /// The exchanges with these ids, each with those that the same bot began in the same turn when they want an answer.
    pub async fn bot_exchanges(&self, profile: &str, ids: &[String]) -> Vec<BotExchange> {
        if ids.is_empty() || !self.bots_on() {
            return Vec::new();
        }
        let read = self.store.bot_exchanges(profile, ids).await;
        let read = read.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the exchanges {ids:?}: {err}"));
            Vec::new()
        });
        let mut shown = Vec::with_capacity(read.len());
        for exchange in &read {
            shown.push(BotExchange {
                group: group_of(exchange, &read),
                ask: self.open_ask_of(profile, exchange).await,
                ..exchange_wire(exchange)
            });
        }
        shown
    }

    async fn open_ask_of(&self, profile: &str, exchange: &[BotMessage]) -> Option<String> {
        let newest = exchange.iter().rfind(|message| !message.ask.is_empty())?;
        let asked = self
            .store
            .for_profile(profile)
            .get_ask(&newest.ask)
            .await
            .ok()?;
        asked.reply.is_none().then_some(asked.id)
    }
}
