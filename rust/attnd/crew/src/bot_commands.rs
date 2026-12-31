use std::sync::Arc;

use attn_foundation::command::{
    BotLsArgs, BotNewArgs, BotRemoveArgs, BotRevertArgs, BotSetArgs, BotShowArgs, Caller,
    HandlerError, Then,
};
use attn_foundation::protocol::cli_text;
use attn_foundation::setting::{BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED};
use attn_protocol::{
    BotExchangesGetMessage, BotExchangesMessage, BotListResult, BotNewMessage, BotRemoveMessage,
    BotRemoveResult, BotRevertMessage, BotSetMessage, BotVersionsGetMessage, BotVersionsMessage,
    ProfileID, ProfileRef, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, Denied, From, Recovery, Rules, within_profile};
use attn_store::BotChange;
use serde_json::{Map, Value, json};

use crate::bots::ChangedBot;
use crate::prelude::*;
use attnd_base::crew::bot_commands::BOTS_UPDATED;
use attnd_base::crew::bots::versions_wire;
use attnd_base::crew::filled;
use attnd_base::daemon::facts::{BOT_CHANGED, SETTING_CHANGED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

/// Answers a refused command by its request.
macro_rules! answers_request {
    () => {
        Rules {
            refuses: Some(|d: &Daemon, client, m, refusal| {
                d.answer_command(client, Some(&m.request_id), Err(refusal.reason()));
            }),
            ..Rules::default()
        }
    };
}

pub fn register(f: &mut Features) {
    f.catalog_legacy("bot ls", Daemon::run_bot_ls);
    f.catalog_legacy("bot show", Daemon::run_bot_show);
    f.catalog_legacy("bot new", Daemon::run_bot_new);
    f.catalog_legacy("bot set", Daemon::run_bot_set);
    f.catalog_legacy("bot revert", Daemon::run_bot_revert);
    f.catalog_legacy("bot remove", Daemon::run_bot_remove);
    f.commands.app(
        Daemon::bot_versions_get,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotVersionsGetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::bot_exchanges_get,
        Beside,
        within_profile(|_: &Daemon, _, _: &BotExchangesGetMessage| Box::pin(async { Ok(()) })),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::bot_new_app,
        Beside,
        within_profile(|_: &Daemon, _, _: &BotNewMessage| Box::pin(async { Ok(()) })),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::bot_set_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_revert_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotRevertMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_remove_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotRemoveMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.first_screen(|d, profile| async move {
        let bots = d.bots_for(&profile).await;
        let shown = (!bots.is_empty()).then(|| ("bots".into(), json!(bots)));
        Ok(shown.into_iter().collect())
    });
    f.snapshot(BOTS_UPDATED, |d, profile| async move {
        let bots = json!(d.bots_for(&profile).await);
        Ok(Map::<String, Value>::from_iter([
            ("bots".into(), bots),
            ("profile_id".into(), json!(profile)),
        ]))
    });
    f.projections.on([BOT_CHANGED], |d, _| async move {
        d.project_snapshot(BOTS_UPDATED).await;
    });
    f.projections.on([SETTING_CHANGED], |d, event| async move {
        let shapes_bots = [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED];
        if shapes_bots
            .iter()
            .any(|setting| setting.key == event.subject)
        {
            d.project_snapshot(BOTS_UPDATED).await;
        }
    });
}

#[methods]
impl Daemon {
    /// The profile that the caller acts in, unless bots are off.
    pub(super) async fn bots_profile(&self, caller: &Caller) -> Result<ProfileID, HandlerError> {
        self.bots_refusal()?;
        let (session, profile) = (&caller.session, ProfileRef::new(&caller.profile));
        Ok(self.resolve_garden_profile(session, &profile, "").await?.id)
    }

    /// A bot that no profile has is refused by the command itself. No bot can be named like the id of another.
    pub(super) async fn require_bot_in_profile(
        &self,
        profile: &str,
        named: &str,
    ) -> Result<(), Denied> {
        let elsewhere = match self.bot_with_id(named.trim()).await {
            Ok(Some(bot)) => !bot.profile_id.is_empty() && bot.profile_id != profile,
            _ => false,
        };
        if !elsewhere {
            return Ok(());
        }
        Err(Denied {
            reason: format!("bot {} belongs to another profile", named.trim()),
            refusal: None,
        })
    }

    pub(super) fn answer_bot_command(
        &self,
        client: &Arc<WsClient>,
        request_id: &str,
        done: Result<(), HandlerError>,
    ) {
        let why = done
            .err()
            .map(|err| cli_text(&err.to_string()).into_owned());
        let outcome = why.as_deref().map_or(Ok(()), Err);
        self.answer_command(client, Some(request_id), outcome);
    }

    async fn run_bot_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: BotLsArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.bots_profile(&caller).await?;
        let mut bots = Vec::new();
        for bot in &self.store.for_profile(profile.as_str()).bots().await? {
            bots.push(self.bot_wire(bot).await);
        }
        Then::answer(&BotListResult { bots })
    }

    async fn run_bot_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotShowArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.bots_profile(&caller).await?;
        let found = self.bot_named(profile.as_str(), &args.bot).await?;
        let store = self.store.for_profile(profile.as_str());
        let versions = store.bot_versions(&found.id).await?;
        let mut wire = self.bot_wire(&found).await;
        wire.versions = Some(versions_wire(versions)).filter(|kept| !kept.is_empty());
        Then::answer(&wire)
    }

    async fn run_bot_new(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotNewArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.bots_profile(&caller).await?;
        let made = self.new_bot(profile.as_str(), &args.name).await?;
        let mut wire = self.bot_wire(&made).await;
        match self.newest_end(&made.session_id).await {
            Ok(Some(end)) if end.not_started => {
                wire.start_error = Some(end.said().into());
            }
            Ok(_) => {}
            Err(err) => {
                let name = &made.name;
                self.logf(&format!("bots: read whether {name} started: {err}"));
            }
        }
        Then::answer(&wire)
    }

    async fn run_bot_set(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotSetArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.bots_profile(&caller).await?;
        let change = ChangedBot {
            stored: BotChange {
                name: filled(&args.name),
                description: args.description,
                instructions: args.instructions,
                by: None,
            },
            model: args.model,
            effort: args.effort,
            from: SessionID::new(caller.session),
        };
        let set = self.set_bot(profile.as_str(), &args.bot, change).await?;
        Then::answer(&self.bot_wire(&set).await)
    }

    async fn run_bot_revert(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotRevertArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.bots_profile(&caller).await?;
        let only = args.version.unwrap_or_default();
        let reverted = self.revert_bot(
            profile.as_str(),
            &args.bot,
            &args.what,
            only,
            &caller.session,
        );
        Then::answer(&self.bot_wire(&reverted.await?).await)
    }

    async fn run_bot_remove(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotRemoveArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.bots_profile(&caller).await?;
        let bot = self.remove_bot(profile.as_str(), &args.bot).await?.id;
        Then::answer(&BotRemoveResult { bot })
    }

    async fn bot_new_app(self: Arc<Self>, from: From<Self>, m: BotNewMessage) {
        let profile = from.profile;
        let made = async {
            self.bots_refusal()?;
            self.new_bot(&profile, &m.name).await
        };
        let made = made.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, made);
    }

    async fn bot_set_app(self: Arc<Self>, from: From<Self>, m: BotSetMessage) {
        let profile = from.profile;
        let change = ChangedBot {
            stored: BotChange {
                name: m.name,
                description: m.description,
                instructions: m.instructions,
                by: None,
            },
            model: String::new(),
            effort: String::new(),
            from: SessionID::default(),
        };
        let set = async {
            self.bots_refusal()?;
            self.set_bot(&profile, &m.bot, change).await
        };
        let set = set.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, set);
    }

    async fn bot_revert_app(self: Arc<Self>, from: From<Self>, m: BotRevertMessage) {
        let profile = from.profile;
        let reverted = async {
            self.bots_refusal()?;
            let only = m.version.unwrap_or_default();
            self.revert_bot(&profile, &m.bot, m.what.as_str(), only, "")
                .await
        };
        let reverted = reverted.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, reverted);
    }

    async fn bot_remove_app(self: Arc<Self>, from: From<Self>, m: BotRemoveMessage) {
        let profile = from.profile;
        let removed = async {
            self.bots_refusal()?;
            self.remove_bot(&profile, &m.bot).await
        };
        let removed = removed.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, removed);
    }

    async fn bot_exchanges_get(self: Arc<Self>, from: From<Self>, m: BotExchangesGetMessage) {
        let answer = BotExchangesMessage {
            exchanges: self
                .bot_exchanges(&from.profile, std::slice::from_ref(&m.exchange))
                .await,
            exchange: m.exchange,
            ..BotExchangesMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn bot_versions_get(self: Arc<Self>, from: From<Self>, m: BotVersionsGetMessage) {
        if !self.bots_on() {
            return;
        }
        let store = self.store.for_profile(&from.profile);
        match store.bot_versions(&m.bot).await {
            Ok(versions) => {
                let answer = BotVersionsMessage {
                    bot: m.bot,
                    versions: versions_wire(versions),
                    ..BotVersionsMessage::new()
                };
                self.send_to_client(&from.client, &answer);
            }
            Err(err) => self.logf(&format!("bots: read the versions of {}: {err}", m.bot)),
        }
    }
}
pub(crate) use answers_request;
