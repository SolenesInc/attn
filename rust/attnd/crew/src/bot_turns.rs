use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use attn_documents::bot;
use attn_documents::bot::Bot;
use attn_foundation::statemarker;
use attn_harness::chatlog::{CARD_ENTRY, Chat, Data, Entry, Kind, Outcome};
use attn_protocol::{Ask, SessionID, SessionState};
use attn_rt::bus::Event;
use attn_rt::{golang, pausepoint};
use attn_session_monitor::Policy;
use serde_json::json;

use crate::bots::{BOT_ASK_CARDS, BOT_ASK_SCREEN};
use crate::prelude::*;
use crate::routine_cards::{BotCard, ROUTINE_RUN_CARDS, UNSTARTED_RUN_CARDS};
use crate::routine_runs::said_time;
use attnd_base::crew::bot_turns::BotSaid;
use attnd_base::daemon::facts::{ASK_CLOSED, BOT_CHANGED, SESSION_STATE_CHANGED};
use attnd_base::pausepoints::BOT_ROW_KEPT;
use attnd_macros::methods;
use attnd_state::crew::CountedChat;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.step(Step::KeepBotRows, |d, _| async move {
        let keeping = d.clone();
        d.life.go("keepBotRows", async move {
            keeping.keep_every_bot_row().await;
        });
        Ok(())
    });
    f.reactions.on([ASK_CLOSED], |d, event| async move {
        let closing = d.clone();
        d.life.go("botQuestionClosed", async move {
            closing.bot_question_closed(&event.subject).await;
        });
    });
    f.reactions
        .on([SESSION_STATE_CHANGED], |d, event| async move {
            if d.policy_of(&event.subject).bot {
                let ending = d.clone();
                d.life.go("botRunEnded", async move {
                    ending.bot_run_ended(&event).await;
                });
            }
        });
}

fn millis_of(at: SystemTime) -> i64 {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as i64
}

fn said_by(last: Option<&Entry>) -> BotSaid {
    let Some(last) = last else {
        return BotSaid::default();
    };
    match &*last.data {
        Data::Card(card) => BotSaid {
            line: card.text.clone(),
            asks: is_card(last, BOT_ASK_CARDS),
            rings_as: last.id.clone(),
            in_run: !card.run.is_empty(),
            seq: last.seq,
            at: Some(said_time(card.at)),
            ..BotSaid::default()
        },
        Data::Assistant(said) => BotSaid {
            line: bot::first_line(&statemarker::strip(&said.text)),
            rings_as: match last.is_sent_alone() {
                true => last.id.clone(),
                false => String::new(),
            },
            in_run: true,
            sent_alone: last.is_sent_alone(),
            seq: last.seq,
            at: Some(said_time(said.at)),
            ..BotSaid::default()
        },
        _ => BotSaid::default(),
    }
}

/// Skips the end of the run that it was said in. A compaction ends too, and is no run.
async fn run_ended_after(chat: &Chat, said: &BotSaid) -> Result<bool, attn_harness::Error> {
    let mut seq = said.seq;
    if said.in_run {
        let Some(own) = chat.first(seq, Kind::End).await? else {
            return Ok(false);
        };
        seq = own.seq;
    }
    while let Some(end) = chat.first(seq, Kind::End).await? {
        seq = end.seq;
        let quiet = matches!(&*end.data, Data::End(end) if end.outcome == Outcome::NO_REPLY);
        if !quiet && chat.run_before(seq).await?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_card(entry: &Entry, cards: &str) -> bool {
    let key = entry.id.strip_prefix(CARD_ENTRY);
    key.is_some_and(|key| key.starts_with(cards))
}

fn turn_owed(turn: &attn_harness::runtime::TurnStamps) -> bool {
    turn.opened_at > turn.settled_at
}

#[methods]
impl Daemon {
    pub fn policy_of(&self, session: &str) -> Policy {
        let monitor = self.session_monitor(session);
        monitor.map(|monitor| monitor.policy()).unwrap_or_default()
    }

    /// The runtime core that the fact carries, or the session's now when it carries none.
    pub(super) async fn session_event_core(
        &self,
        event: &Event,
    ) -> Option<attn_harness::runtime::RuntimeCore> {
        match self.carried_core(event) {
            Some(core) => Some(core),
            None => self
                .session_runtime_view(&event.subject)
                .await
                .map(|view| view.record.core),
        }
    }

    async fn bot_run_ended(self: &Arc<Self>, event: &Event) {
        let session = &event.subject;
        let Some(core) = self.session_event_core(event).await else {
            return;
        };
        let state = &core.state;
        let Some(bot) = self.bot_of_session(session).await else {
            return;
        };
        if *state != SessionState::Idle && *state != SessionState::WaitingInput {
            self.keep_bot_row(&bot).await;
            return;
        }
        self.place_workers_lines(&bot).await;
        self.place_exchange_lines(&bot).await;
        if !turn_owed(&core.turn) {
            self.show_open_question(&bot).await;
            return;
        }
        let seen = self.bot_chat_seen(session);
        let said = self.keep_bot_row(&bot).await;
        let has_reply = !said.line.is_empty() && !self.only_reacted(&core, session, &said).await;
        if has_reply || *state != SessionState::Idle {
            pausepoint::at(BOT_ROW_KEPT).await;
            if seen {
                self.settle_seen_chat(session).await;
            }
            return;
        }
        let live = self.session_runtime_view(session).await;
        let went_on = live.is_some_and(|live| {
            let live = &live.record.core;
            !turn_owed(&live.turn)
                || live.turn.opened_at != core.turn.opened_at
                || live.state != SessionState::Idle
        });
        if went_on {
            return;
        }
        if let Err(err) = self.monitor_command(session, "settle", None, "").await {
            let name = &bot.name;
            self.logf(&format!(
                "bots: settle the chat of {name}, which has no reply: {err}"
            ));
        }
    }

    /// Whether the bot answered with an emoji alone since the turn was last settled, and said nothing new.
    async fn only_reacted(
        &self,
        core: &attn_harness::runtime::RuntimeCore,
        session: &str,
        said: &BotSaid,
    ) -> bool {
        let settled = core.turn.settled_at;
        if said.at > settled {
            return false;
        }
        let Ok(log) = self.open_chat_log().await else {
            return false;
        };
        let since = settled.map_or(i64::MIN, millis_of);
        let reacted = log.chat(session).only_reacted_since(since).await;
        reacted.unwrap_or_else(|err| {
            self.logf(&format!(
                "bots: read whether the chat {session} only reacted: {err}"
            ));
            false
        })
    }

    /// Shows the ask of the bot, of its worker or of its routine in the bot's own chat.
    pub async fn place_bot_question(self: &Arc<Self>, bot: &Bot, asked: &Ask) {
        if asked.session_id.as_str() == bot.session_id {
            self.asked_about_messages(bot, &asked.id).await;
        }
        let of_routine = self
            .routine_of_session(asked.session_id.as_str())
            .await
            .is_some();
        let card = BotCard {
            screen: BOT_ASK_SCREEN,
            key: format!("{BOT_ASK_CARDS}{}", asked.id),
            subject: json!({"ask": asked.id}),
            text: format!("Asked you: {}", attn_asks::ask::plain(&asked.subject)),
            by_agent: !of_routine,
        };
        if let Err(err) = self.place_bot_card(bot, card).await {
            let (ask, id) = (&asked.id, &bot.id);
            self.logf(&format!(
                "bots: place the card of the ask {ask} of {id}: {err}"
            ));
            return;
        }
        self.show_open_question(bot).await;
    }

    /// Opens the resting bot's turn for a question that the user has not seen, where no reply opened it.
    async fn show_open_question(self: &Arc<Self>, bot: &Bot) {
        let session = &bot.session_id;
        let said = self.keep_bot_row(bot).await;
        let Some(view) = self.session_runtime_view(session).await else {
            return;
        };
        let core = &view.record.core;
        if !said.asks || core.state != SessionState::Idle {
            return;
        }
        if turn_owed(&core.turn)
            || said.at <= core.turn.settled_at
            || self.seen_chats().contains(session.as_str())
        {
            return;
        }
        if let Err(err) = self.monitor_command(session, "surface", None, "").await {
            let name = &bot.name;
            self.logf(&format!(
                "bots: open the turn of {name} for its question: {err}"
            ));
        }
    }

    /// Opens the bot's turn for a message that no run of its own rings for.
    pub async fn show_message_sent_alone(self: &Arc<Self>, session: &str) {
        let Some(bot) = self.bot_of_session(session).await else {
            return;
        };
        self.keep_bot_row(&bot).await;
        if self.seen_chats().contains(session) {
            return;
        }
        if let Err(err) = self.monitor_command(session, "surface", None, "").await {
            let name = &bot.name;
            self.logf(&format!(
                "bots: open the turn of {name} for its message: {err}"
            ));
        }
    }

    async fn bot_question_closed(self: &Arc<Self>, ask: &str) {
        let Some(bot) = self.bot_that_asked(ask).await else {
            return;
        };
        let session = &bot.session_id;
        let said = self.keep_bot_row(&bot).await;
        let Some(view) = self.session_runtime_view(session).await else {
            return;
        };
        let core = &view.record.core;
        if core.state != SessionState::Idle
            || !turn_owed(&core.turn)
            || said.at > core.turn.settled_at
        {
            return;
        }
        if let Err(err) = self.monitor_command(session, "settle", None, "").await {
            let name = &bot.name;
            self.logf(&format!(
                "bots: settle the chat of {name}, whose question closed: {err}"
            ));
        }
    }

    /// Finds the bot by its card, because a withdrawn ask is gone from the store.
    async fn bot_that_asked(&self, ask: &str) -> Option<Bot> {
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: find who asked {ask}: {err}"));
            Vec::new()
        });
        let log = self.open_chat_log().await.ok()?;
        let card = format!("{CARD_ENTRY}{BOT_ASK_CARDS}{ask}");
        for bot in bots {
            match log.chat(&bot.session_id).entry(&card).await {
                Ok(Some(_)) => return Some(bot),
                Ok(None) => {}
                Err(err) => {
                    let name = &bot.name;
                    self.logf(&format!(
                        "bots: look for the ask {ask} in the chat of {name}: {err}"
                    ));
                }
            }
        }
        None
    }

    /// Shows in the bot's row what its chat said last, when, and how much of it the user has not seen.
    pub(super) async fn keep_bot_row(&self, bot: &Bot) -> BotSaid {
        let mut rows = self.crew.bot_rows.lock().await;
        let session = &bot.session_id;
        let said = self.bot_last_said(session).await;
        let session_id = SessionID::new(session);
        let counted = rows.entry(session_id.clone()).or_default();
        let Some(unread) = self.unread_of(session, counted).await else {
            return said;
        };
        let at = said.row_at.map(golang::rfc3339).unwrap_or_default();
        let facts = vec![Event::new(BOT_CHANGED, &bot.id)];
        let written = self
            .store
            .set_bot_row(&session_id, &said.row, &at, unread, facts)
            .await;
        match written {
            Ok(true) => self.announce_committed().await,
            Ok(false) => {}
            Err(err) => {
                let name = &bot.name;
                self.logf(&format!("bots: keep the row of {name}: {err}"));
            }
        }
        said
    }

    /// How many messages, open questions and failed runs came since the chat's turn was last settled, while it is open.
    /// None when that cannot be read.
    async fn unread_of(&self, session: &str, counted: &mut CountedChat) -> Option<i64> {
        let view = self.session_runtime_view(session).await?;
        let core = &view.record.core;
        let settles = core.state == SessionState::Idle && self.bot_chat_seen(session);
        if !turn_owed(&core.turn) || settles {
            return Some(0);
        }
        let since = core.turn.settled_at.map_or(i64::MIN, millis_of);
        if counted.since != since {
            *counted = CountedChat {
                since,
                ..CountedChat::default()
            };
        }
        let log = self.open_chat_log().await.ok()?;
        let speaks = |key: &str| {
            [BOT_ASK_CARDS, ROUTINE_RUN_CARDS, UNSTARTED_RUN_CARDS]
                .iter()
                .any(|cards| key.starts_with(cards))
        };
        let came = log
            .chat(session)
            .said_since(since, counted.read_to, speaks)
            .await;
        let came = came
            .inspect_err(|err| {
                self.logf(&format!("bots: count what came in {session}: {err}"));
            })
            .ok()?;
        if !came.joined {
            (counted.read_to, counted.messages) = (None, 0);
            counted.asks.clear();
        }
        let (mut messages, mut asks) = (counted.messages, counted.asks.clone());
        for entry in came.entries.iter().rev() {
            let key = entry.id.strip_prefix(CARD_ENTRY);
            let ask = key.and_then(|key| key.strip_prefix(BOT_ASK_CARDS));
            let ended = came.newest_end.is_some_and(|end| entry.seq < end);
            match ask {
                Some(ask) => asks.push(ask.into()),
                None => messages += 1,
            }
            if ended {
                (counted.messages, counted.asks) = (messages, asks.clone());
            }
        }
        counted.read_to = came.newest_end.or(counted.read_to);
        let mut unread = messages;
        for ask in &asks {
            unread += i64::from(self.asks_still(ask).await);
        }
        Some(unread)
    }

    async fn keep_every_bot_row(&self) {
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read every bot: {err}"));
            Vec::new()
        });
        for bot in bots {
            self.keep_bot_row(&bot).await;
        }
    }

    /// Whether a card or standalone message arrived after any ended run, so that it is the news.
    pub async fn standalone_is_newest(&self, session: &str, said: &BotSaid) -> bool {
        if said.rings_as.is_empty() {
            return false;
        }
        let Ok(log) = self.open_chat_log().await else {
            return false;
        };
        let chat = log.chat(session);
        let after = if said.sent_alone {
            match chat.first(said.seq, Kind::End).await {
                Ok(Some(own)) => own.seq,
                Ok(None) => return false,
                Err(err) => {
                    self.logf(&format!(
                        "bots: read the end of the message in {session}: {err}"
                    ));
                    return false;
                }
            }
        } else {
            said.seq
        };
        let ended = chat.shown_end_after(after).await;
        let ended = ended.unwrap_or_else(|err| {
            self.logf(&format!(
                "bots: read whether a run of the chat {session} ended after its newest news: {err}"
            ));
            true
        });
        !ended
    }

    /// Whether a run that shows has ended after the run that said it, or after a card that no run was open for.
    pub async fn said_earlier(&self, session: &str, said: &BotSaid) -> bool {
        if said.seq == 0 {
            return false;
        }
        let Ok(log) = self.open_chat_log().await else {
            return false;
        };
        let ended = run_ended_after(&log.chat(session), said).await;
        ended.unwrap_or_else(|err| {
            self.logf(&format!(
                "bots: read whether a run of the chat {session} ended after what it said last: {err}"
            ));
            false
        })
    }

    pub async fn bot_last_said(&self, session: &str) -> BotSaid {
        let Ok(log) = self.open_chat_log().await else {
            return BotSaid::default();
        };
        let record = log.chat(session);
        let mut asks = HashMap::new();
        let last = self.last_spoken(&record, &mut asks, true).await;
        let last = last.unwrap_or_else(|err| {
            self.logf(&format!(
                "bots: read what the chat {session} said last: {err}"
            ));
            None
        });
        let mut said = said_by(last.as_ref());
        if !last.is_some_and(|last| is_card(&last, UNSTARTED_RUN_CARDS)) {
            said.row = said.line.clone();
            said.row_at = said.at;
            return said;
        }
        let in_row = self.last_spoken(&record, &mut asks, false).await;
        let in_row = in_row.unwrap_or_else(|err| {
            self.logf(&format!(
                "bots: read what the row of the chat {session} says: {err}"
            ));
            None
        });
        let in_row = said_by(in_row.as_ref());
        (said.row, said.row_at) = (in_row.line, in_row.at);
        said
    }

    /// The newest entry that speaks for the bot, where an ask speaks while it is open. `asks` keeps which are.
    async fn last_spoken(
        &self,
        record: &Chat,
        asks: &mut HashMap<String, bool>,
        with_unstarted_runs: bool,
    ) -> Result<Option<Entry>, attn_harness::Error> {
        loop {
            let speaks = |key: &str| match key.strip_prefix(BOT_ASK_CARDS) {
                Some(ask) => asks.get(ask).copied().unwrap_or(true),
                None => {
                    key.starts_with(ROUTINE_RUN_CARDS)
                        || with_unstarted_runs && key.starts_with(UNSTARTED_RUN_CARDS)
                }
            };
            let last = record.last_said(speaks).await?;
            let ask = last.as_ref().and_then(|last| {
                let key = last.id.strip_prefix(CARD_ENTRY)?;
                key.strip_prefix(BOT_ASK_CARDS)
            });
            let Some(ask) = ask.filter(|ask| !asks.contains_key(*ask)) else {
                return Ok(last);
            };
            let open = self.asks_still(ask).await;
            asks.insert(ask.into(), open);
        }
    }

    async fn asks_still(&self, ask: &str) -> bool {
        match self
            .store
            .across_profiles("check whether bot ask card is still open")
            .get_open_ask(ask)
            .await
        {
            Ok(_) => true,
            Err(err) => {
                if !err.is(attn_store::Kind::AskNotOpen) {
                    self.logf(&format!("bots: read the ask {ask}: {err}"));
                }
                false
            }
        }
    }

    /// Whether the user looks at the bot's chat now.
    pub fn bot_chat_seen(&self, session: &str) -> bool {
        self.seen_chats().contains(session)
    }

    /// Settles the turns of the bots whose chats the user looks at.
    pub async fn settle_seen_bot_chats(self: &Arc<Self>) {
        let seen: Vec<SessionID> = self.seen_chats().into_iter().collect();
        for session in seen {
            if self.policy_of(session.as_str()).bot {
                self.settle_seen_chat(session.as_str()).await;
            }
        }
    }

    async fn settle_seen_chat(self: &Arc<Self>, session: &str) {
        let view = self.session_runtime_view(session).await;
        if !view.is_some_and(|view| {
            view.record.core.state == SessionState::Idle && turn_owed(&view.record.core.turn)
        }) {
            return;
        }
        if let Err(err) = self.monitor_command(session, "settle", None, "").await {
            self.logf(&format!("bots: settle the seen chat {session}: {err}"));
        }
    }
}
