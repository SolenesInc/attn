use std::sync::Arc;

use attn_asks::ask;
use attn_documents::bot::memory::{
    FactChange, FactLine, FactVersion, Memory, Quote, fact_line, fact_lines, memory_of,
    newest_that_fit, words_of_user,
};
use attn_documents::bot::{Bot, Maker};
use attn_foundation::command::{
    CODE_BAD_FACT, CODE_FACT_NOT_FOUND, CODE_QUOTE_NOT_FOUND, HandlerError, refuse,
};
use attn_foundation::protocol;
use attn_harness::chatlog::{Chat, Data, NEWEST, User};
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_transcript::prompts::render_text;
use serde_json::json;

use crate::bots::{BOT_CHANGE_SCREEN, NOT_NEWEST};
use crate::prelude::*;
use crate::routine_cards::BotCard;
use crate::routine_runs::said_time;
use crate::routines::home_zone;
use attnd_base::crew::crew_paths::path_within;
use attnd_base::daemon::facts::BOT_CHANGED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MEMORY_CHANGE: &str = "memory";

const MEMORY_CHANGE_CARDS: &str = "memory/";

/// The limit that bots kept to in the trials of December 2026.
const FACT_CHARS: usize = 500;

/// How much of a bot's memory its agent is given. In the trials of December 2026 this much of 2,500 facts and a search
/// did nearly as well as all of them.
const NOTE_CHARS: usize = 20_000;

/// A search in the same trials answered with this many facts, which held the one sought in 71 of 77 cases.
pub(super) const FOUND_FACTS: usize = 20;

/// Of 24 facts saved in the same trials, the older one on the same thing was the first or second match.
const SIMILAR_FACTS: usize = 3;

const CHAT_PAGE: i64 = 64;

pub(super) enum FactEdit {
    /// The quote is None for a fact that the user wrote.
    Says(String, Option<Quote>),
    Doubted(Quote),
    Kept,
    Removed,
    Reverted,
}

/// How a read of the memory reached the agent.
#[derive(Clone, Copy)]
pub(super) enum MemoryRead {
    All,
    Newest,
    Changes,
    Asked,
    Searched,
}

impl MemoryRead {
    fn as_str(self) -> &'static str {
        match self {
            MemoryRead::All => "all",
            MemoryRead::Newest => "newest",
            MemoryRead::Changes => "changes",
            MemoryRead::Asked => "asked",
            MemoryRead::Searched => "searched",
        }
    }
}

fn chars_of(lines: &[FactLine]) -> usize {
    lines.iter().map(|fact| fact.line.chars().count()).sum()
}

fn joined(lines: &[FactLine]) -> String {
    let lines: Vec<&str> = lines.iter().map(|fact| &*fact.line).collect();
    lines.join("\n")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn checked(text: &str) -> Result<String, HandlerError> {
    let text = one_line(text);
    let chars = text.chars().count();
    let why = match chars {
        0 => "the fact has no text".into(),
        _ if chars > FACT_CHARS => {
            format!("a fact has at most {FACT_CHARS} characters, and this one has {chars}")
        }
        _ => return Ok(text),
    };
    Err(refuse(CODE_BAD_FACT, why).into())
}

fn written(said: &User) -> &str {
    match said.shown.is_empty() {
        true => &said.text,
        false => &said.shown,
    }
}

async fn quote_in(chat: &Chat, words: &str) -> Result<Option<Quote>, HandlerError> {
    let mut before = NEWEST;
    loop {
        let page = chat.page(before, CHAT_PAGE).await?.entries;
        for entry in page.iter().rev() {
            if let Data::User(said) = &*entry.data
                && said.ask.is_empty()
                && let Some(words) = words_of_user(written(said), words)
            {
                let at = protocol::timestamp(said_time(said.at));
                return Ok(Some(Quote { words, at }));
            }
        }
        match page.first() {
            Some(oldest) if page.len() as i64 == CHAT_PAGE => before = oldest.seq,
            _ => return Ok(None),
        }
    }
}

/// The versions of the fact, newest first. An `only` that is not 0 is the version that must be the newest.
fn versions_to_change(
    memory: &Memory,
    fact: i64,
    only: i64,
) -> Result<&[FactVersion], HandlerError> {
    let missing = || refuse(CODE_FACT_NOT_FOUND, format!("there is no fact {fact}"));
    let versions = memory.get(&fact).ok_or_else(missing)?;
    match versions.first() {
        Some(newest) if only != 0 && only != newest.version => {
            let why = format!("version {only} is not the newest version of fact {fact}");
            Err(refuse(NOT_NEWEST, why).into())
        }
        _ => Ok(versions),
    }
}

/// What the fact says after the edit. Without versions it is a new fact.
fn edited(versions: &[FactVersion], edit: FactEdit) -> Result<FactVersion, HandlerError> {
    let newest = versions.first();
    let says = |text: &str, quote| {
        Ok(FactVersion {
            fact: newest.map_or(0, |newest| newest.fact),
            text: checked(text)?,
            quote,
            ..FactVersion::default()
        })
    };
    let newest = match (newest, edit) {
        (None, FactEdit::Says(text, quote)) => return says(&text, quote),
        (None, _) => return Err(refuse(CODE_FACT_NOT_FOUND, "name a fact").into()),
        (Some(newest), FactEdit::Reverted) => {
            let nothing = FactVersion {
                version: 0,
                removed: true,
                ..newest.clone()
            };
            let before = versions.get(1).cloned().unwrap_or(nothing);
            return Ok(FactVersion {
                restored_from: Some(before.version),
                ..before
            });
        }
        (Some(newest), _) if newest.removed => {
            let why = format!("fact {} was removed", newest.fact);
            return Err(refuse(CODE_FACT_NOT_FOUND, why).into());
        }
        (Some(_), FactEdit::Says(text, quote)) => return says(&text, quote),
        (Some(newest), FactEdit::Doubted(doubt)) => FactVersion {
            doubt: Some(doubt),
            ..newest.clone()
        },
        (Some(newest), FactEdit::Kept) => FactVersion {
            doubt: None,
            ..newest.clone()
        },
        (Some(newest), FactEdit::Removed) => FactVersion {
            removed: true,
            ..newest.clone()
        },
    };
    Ok(FactVersion {
        restored_from: None,
        ..newest
    })
}

#[methods]
impl Daemon {
    /// Whether attn keeps what the session's agent remembers: that of a crew member, of a bot, or of a bot's worker in
    /// the bot's folder, where the notes of a harness would reach the bot's next worker.
    pub async fn attn_remembers_for(&self, session: &str) -> bool {
        if self.crew_member_for_session(session).await.is_some()
            || self.bot_running(session).await.is_some()
        {
            return true;
        }
        let Some(bot) = self.bot_of_worker(session).await else {
            return false;
        };
        let (folder, works) = (
            self.bot_folder(&bot).await,
            self.store
                .for_profile(&bot.profile_id)
                .session_ledger_entry(session)
                .await,
        );
        works.is_some_and(|at| {
            !folder.is_empty() && path_within(&folder, at.directory.as_unverified_str())
        })
    }

    pub async fn memory_of_bot(&self, bot: &Bot) -> Result<Memory, HandlerError> {
        Ok(memory_of(self.store.bot_memory(&bot.id).await?))
    }

    /// The words as the user said them, with the time: in an answer to the bot, to the session or to a worker, or in a
    /// message in the chat of the bot or of the session.
    pub(super) async fn quote_from_user(
        &self,
        bot: &Bot,
        session: &SessionID,
        words: &str,
    ) -> Result<Quote, HandlerError> {
        let bot_session = SessionID::new(&bot.session_id);
        let sessions = [&bot_session, session];
        for asked in self.store.asks_answered(sessions, &bot.id).await? {
            let shown = self.read_ask(asked).await?;
            if let Some(reply) = &shown.wire.reply
                && let Some((_, answer)) = ask::question_and_answer(&shown.wire)
                && let Some(words) = words_of_user(&answer, words)
            {
                let at = reply.answered_at.clone();
                return Ok(Quote { words, at });
            }
        }
        let log = self.open_chat_log().await?;
        let others = Some(session.as_str()).filter(|session| *session != bot.session_id);
        for chat in [bot.session_id.as_str()].into_iter().chain(others) {
            if let Some(quote) = quote_in(&log.chat(chat), words).await? {
                return Ok(quote);
            }
        }
        let why = "no message or answer of the user has these words";
        Err(refuse(CODE_QUOTE_NOT_FOUND, why).into())
    }

    /// Makes one change of the bot's memory and shows it in the bot's chat. `fact` is 0 for a new fact, and `session` is
    /// empty for the user. A change that leaves the fact as it is gives its newest version.
    pub(super) async fn change_memory(
        self: &Arc<Self>,
        bot: &Bot,
        (fact, only): (i64, i64),
        edit: FactEdit,
        session: &str,
    ) -> Result<FactVersion, HandlerError> {
        let _held = self.crew.memories.lock(bot.id.clone()).await;
        let memory = self.memory_of_bot(bot).await?;
        let versions = match fact {
            0 => &[],
            fact => versions_to_change(&memory, fact, only)?,
        };
        let before = versions.first();
        let by = self.change_author_of(bot, session).await;
        let after = FactVersion {
            made_by: Some(by),
            made_in: session.into(),
            ..edited(versions, edit)?
        };
        if let Some(same) = before.filter(|before| before.says_as(&after)) {
            return Ok(same.clone());
        }
        let facts = vec![Event::new(BOT_CHANGED, &bot.id)];
        let change = FactChange::between(before, &after);
        let saved = self.store.save_bot_fact(&bot.id, after, facts).await?;
        self.announce_committed().await;
        self.place_memory_change(bot, change, &saved).await;
        self.record_memory_change(bot, change, &saved).await;
        Ok(saved)
    }

    async fn place_memory_change(
        self: &Arc<Self>,
        bot: &Bot,
        change: FactChange,
        saved: &FactVersion,
    ) {
        let (fact, version, title) = (saved.fact, saved.version, change.title());
        let card = BotCard {
            screen: BOT_CHANGE_SCREEN,
            key: format!("{MEMORY_CHANGE_CARDS}{fact}/{version}"),
            subject: json!({
                "bot": bot.id, "what": MEMORY_CHANGE, "fact": fact, "version": version,
                "change": change.as_str(), "name": saved.text,
            }),
            text: format!("{title}: {}", saved.text),
            by_agent: false,
        };
        if let Err(err) = self.place_bot_card(bot, card).await {
            let id = &bot.id;
            self.logf(&format!(
                "bots: place the card of version {version} of fact {fact} of {id}: {err}"
            ));
        }
    }

    async fn record_memory_change(&self, bot: &Bot, change: FactChange, saved: &FactVersion) {
        let session = match &saved.made_in[..] {
            "" => &bot.session_id[..],
            session => session,
        };
        let props = json!({
            "what": change.as_str(), "by": saved.made_by.map(Maker::as_str), "version": saved.version,
            "in_bot_chat": session == bot.session_id, "chars": saved.text.chars().count(),
        });
        self.record_sample("bot_memory_change", session, props)
            .await;
    }

    pub(super) async fn record_memory_read(
        &self,
        bot: &Bot,
        session: &str,
        read: MemoryRead,
        lines: &[FactLine],
    ) {
        let chars = chars_of(lines);
        let props = json!({
            "what": read.as_str(), "in_bot_chat": session == bot.session_id, "facts": lines.len(),
            "chars": chars,
        });
        self.record_sample("bot_memory_read", session, props).await;
    }

    pub(super) async fn fact_lines_of(&self, memory: &Memory) -> Vec<FactLine> {
        let zone = home_zone().await;
        fact_lines(memory, |at| zone.day(at))
    }

    /// Older facts that share words with a new one, as its agent reads them. None when the agent has them all.
    pub(super) async fn similar_facts(
        &self,
        bot: &Bot,
        new: &FactVersion,
    ) -> Result<Vec<String>, HandlerError> {
        let mut facts = self.fact_lines_of(&self.memory_of_bot(bot).await?).await;
        if chars_of(&facts) <= NOTE_CHARS {
            return Ok(Vec::new());
        }
        facts.retain(|fact| fact.fact != new.fact);
        let similar = self.store.search_facts(facts, &new.text).await?;
        let similar = similar.into_iter().take(SIMILAR_FACTS);
        Ok(similar.map(|fact| fact.line).collect())
    }

    /// What the agent of the session is told of the bot's memory: when it was told nothing yet, all of it or as much of
    /// the newest as `NOTE_CHARS` holds, then only what others changed since `had`. Gives the number of the newest change
    /// with it.
    pub(super) async fn memory_note(
        &self,
        bot: &Bot,
        session: &str,
        had: Option<i64>,
    ) -> Result<(String, i64), HandlerError> {
        if had == Some(bot.memory_version) {
            return Ok((String::new(), bot.memory_version));
        }
        let memory = self.memory_of_bot(bot).await?;
        let Some(had) = had else {
            let note = self.memory_at_start(bot, session, &memory).await;
            return Ok((note, bot.memory_version));
        };
        let is_news = |version: &FactVersion| version.change > had && version.made_in != session;
        let zone = home_zone().await;
        let news = memory
            .iter()
            .filter(|(_, versions)| versions.iter().any(is_news));
        let lines: Vec<FactLine> = news
            .map(|(&fact, versions)| FactLine {
                fact,
                change: versions[0].change,
                line: fact_line(versions, |at| zone.day(at)).unwrap_or(format!("{fact}. Removed.")),
            })
            .collect();
        if lines.is_empty() {
            return Ok((String::new(), bot.memory_version));
        }
        self.record_memory_read(bot, session, MemoryRead::Changes, &lines)
            .await;
        let note = render_text("session", "memory-note", &[("bot_memory", &joined(&lines))]);
        Ok((note, bot.memory_version))
    }

    /// The first note on the memory, empty for a bot that remembers nothing.
    async fn memory_at_start(&self, bot: &Bot, session: &str, memory: &Memory) -> String {
        let facts = self.fact_lines_of(memory).await;
        let total = facts.len();
        let shown = newest_that_fit(facts, NOTE_CHARS);
        if total == 0 {
            return String::new();
        }
        let facts = joined(&shown);
        if shown.len() == total {
            self.record_memory_read(bot, session, MemoryRead::All, &shown)
                .await;
            return render_text("session", "memory-list", &[("bot_memory", &facts)]);
        }
        self.record_memory_read(bot, session, MemoryRead::Newest, &shown)
            .await;
        let of_note = [
            ("bot_memory", &*facts),
            ("bot_facts_shown", &shown.len().to_string()),
            ("bot_facts_total", &total.to_string()),
        ];
        render_text("session", "memory-newest", &of_note)
    }
}
