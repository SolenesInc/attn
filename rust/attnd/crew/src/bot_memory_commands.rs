use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_documents::bot::memory::{FactVersion, Quote, fact_line};
use attn_foundation::command::{
    BotMemoryDoubtArgs, BotMemoryLsArgs, BotMemoryRemoveArgs, BotMemoryRevertArgs,
    BotMemorySaveArgs, CODE_NO_BOT, Caller, HandlerError, Then, refuse,
};
use attn_protocol::{
    BotFact, BotFactVersion, BotMemoryChangeResult, BotMemoryGetMessage, BotMemoryKeepMessage,
    BotMemoryListResult, BotMemoryMessage, BotMemoryRemoveMessage, BotMemoryRevertMessage,
    BotMemorySetMessage, BotQuote,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};

use crate::bot_commands::answers_request;
use crate::bot_memory::{FactEdit, MemoryRead};
use crate::prelude::*;
use crate::routines::home_zone;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.catalog("bot memory ls", Daemon::run_bot_memory_ls);
    f.catalog("bot memory save", Daemon::run_bot_memory_save);
    f.catalog("bot memory doubt", Daemon::run_bot_memory_doubt);
    f.catalog("bot memory remove", Daemon::run_bot_memory_remove);
    f.catalog("bot memory revert", Daemon::run_bot_memory_revert);
    f.commands.app(
        Daemon::bot_memory_get,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotMemoryGetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::bot_memory_set_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotMemorySetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_memory_keep_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotMemoryKeepMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_memory_remove_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotMemoryRemoveMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_memory_revert_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotMemoryRevertMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
}

fn quote_wire(quote: Quote) -> BotQuote {
    BotQuote {
        words: quote.words,
        at: quote.at,
    }
}

fn fact_wire(fact: i64, versions: Vec<FactVersion>) -> BotFact {
    let versions = versions.into_iter().map(|version| BotFactVersion {
        version: version.version,
        text: version.text,
        quote: version.quote.map(quote_wire),
        doubt: version.doubt.map(quote_wire),
        removed: version.removed,
        restored_from: version.restored_from,
        saved_at: version.saved_at,
    });
    BotFact {
        fact,
        versions: versions.collect(),
    }
}

fn is_removed(fact: &BotFact) -> bool {
    fact.versions.first().is_some_and(|newest| newest.removed)
}

fn answer(saved: FactVersion) -> Result<Then, HandlerError> {
    Then::answer(&BotMemoryChangeResult {
        fact: saved.fact,
        version: saved.version,
        text: saved.text,
        removed: saved.removed,
    })
}

#[methods]
impl Daemon {
    /// Every fact of a bot by number, the removed ones too.
    pub async fn bot_memory_shown(&self, bot: &Bot) -> Vec<BotFact> {
        let memory = self.memory_of_bot(bot).await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the memory of {}: {err}", bot.id));
            Default::default()
        });
        let facts = memory.into_iter();
        facts.map(|(fact, of)| fact_wire(fact, of)).collect()
    }

    async fn bot_memory_get(self: Arc<Self>, from: From<Self>, m: BotMemoryGetMessage) {
        let Some(bot) = self.bot_to_show(&from.profile, &m.bot).await else {
            return;
        };
        let answer = BotMemoryMessage {
            facts: self.bot_memory_shown(&bot).await,
            bot: bot.id,
            ..BotMemoryMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    /// Makes a change that the user made on a page or a card.
    async fn change_memory_for_user(
        self: &Arc<Self>,
        (from, request): (&From<Self>, &str),
        bot: &str,
        (fact, only): (i64, Option<i64>),
        edit: FactEdit,
    ) {
        let changed = async {
            self.bots_refusal()?;
            let bot = self.bot_named(&from.profile, bot).await?;
            let only = only.unwrap_or_default();
            let changed = self.change_memory(&bot, (fact, only), edit, "").await;
            changed.map(drop)
        };
        let client: &Arc<WsClient> = &from.client;
        self.answer_bot_command(client, request, changed.await);
    }

    async fn bot_memory_set_app(self: Arc<Self>, from: From<Self>, m: BotMemorySetMessage) {
        let fact = (m.fact.unwrap_or_default(), m.version);
        let says = FactEdit::Says(m.text, None);
        self.change_memory_for_user((&from, &m.request_id), &m.bot, fact, says)
            .await;
    }

    async fn bot_memory_keep_app(self: Arc<Self>, from: From<Self>, m: BotMemoryKeepMessage) {
        let fact = (m.fact, m.version);
        self.change_memory_for_user((&from, &m.request_id), &m.bot, fact, FactEdit::Kept)
            .await;
    }

    async fn bot_memory_remove_app(self: Arc<Self>, from: From<Self>, m: BotMemoryRemoveMessage) {
        let fact = (m.fact, m.version);
        self.change_memory_for_user((&from, &m.request_id), &m.bot, fact, FactEdit::Removed)
            .await;
    }

    async fn bot_memory_revert_app(self: Arc<Self>, from: From<Self>, m: BotMemoryRevertMessage) {
        let fact = (m.fact, m.version);
        self.change_memory_for_user((&from, &m.request_id), &m.bot, fact, FactEdit::Reverted)
            .await;
    }

    /// The bot whose own agent calls.
    async fn bot_calling(&self, caller: &Caller) -> Result<Bot, HandlerError> {
        self.bots_refusal()?;
        let bot = self.bot_running(&caller.session).await;
        bot.ok_or_else(|| {
            let why = "only a bot's own agent changes what the bot remembers";
            refuse(CODE_NO_BOT, why).into()
        })
    }

    async fn run_bot_memory_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotMemoryLsArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_asked(&caller, &args.bot).await?;
        let memory = self.memory_of_bot(&bot).await?;
        let running = self.bot_running(&caller.session).await;
        if running.is_some_and(|running| running.id == bot.id) {
            let zone = home_zone().await;
            let line = |of: &Vec<FactVersion>| fact_line(of, |at| zone.day(at));
            let lines: Vec<_> = memory.values().filter_map(line).collect();
            self.record_memory_read(&bot, &caller.session, MemoryRead::Asked, &lines)
                .await;
        }
        let shown = memory.into_iter().map(|(fact, of)| fact_wire(fact, of));
        let (removed, facts): (Vec<_>, Vec<_>) = shown.partition(is_removed);
        let removed = Some(removed).filter(|removed| !removed.is_empty());
        Then::answer(&BotMemoryListResult { facts, removed })
    }

    async fn run_bot_memory_save(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotMemorySaveArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_calling(&caller).await?;
        let session = &caller.session;
        let quote = self.quote_from_user(&bot, session, &args.quote).await?;
        let fact = (args.fact.unwrap_or_default(), 0);
        let says = FactEdit::Says(args.text, Some(quote));
        answer(self.change_memory(&bot, fact, says, session).await?)
    }

    async fn run_bot_memory_doubt(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotMemoryDoubtArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_calling(&caller).await?;
        let session = &caller.session;
        let quote = self.quote_from_user(&bot, session, &args.quote).await?;
        let doubt = FactEdit::Doubted(quote);
        let fact = (args.fact.unwrap_or_default(), 0);
        answer(self.change_memory(&bot, fact, doubt, session).await?)
    }

    async fn run_bot_memory_remove(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotMemoryRemoveArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_calling(&caller).await?;
        let fact = (args.fact.unwrap_or_default(), 0);
        let removed = self.change_memory(&bot, fact, FactEdit::Removed, &caller.session);
        answer(removed.await?)
    }

    async fn run_bot_memory_revert(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotMemoryRevertArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_calling(&caller).await?;
        let fact = (
            args.fact.unwrap_or_default(),
            args.version.unwrap_or_default(),
        );
        let reverted = self.change_memory(&bot, fact, FactEdit::Reverted, &caller.session);
        answer(reverted.await?)
    }
}
