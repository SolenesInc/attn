//! Cards that an agent or the daemon puts in a chat.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::{
    CODE_NOT_FOUND, Caller, ChatPlaceArgs, HandlerError, Then, refuse, usage,
};
use attn_harness::RawJson;
use attn_harness::harness::Card;
use attn_modules::modules::Place;
use attn_protocol::{ChatPlaceMessage, ChatPlaceResult, SessionID};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, golang};
use serde_json::value::RawValue;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("chat place", Daemon::run_chat_place);
    f.commands.machine(false, Daemon::place_chat_card);
}

/// Which of the things that a card's subject can name its key stands for.
pub enum Named {
    Ask,
    Seed,
    Bot,
}

#[methods]
impl Daemon {
    async fn run_chat_place(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: ChatPlaceArgs,
    ) -> Result<Then, HandlerError> {
        let (module, screen) = args.card.split_once('/').unwrap_or((&args.card, ""));
        let profile = self.modules_profile(&caller).await?;
        if self.chat_of(&caller.session).await.is_err() {
            let why = format!(
                "chat place puts a card in the chat of the session running it, and {} is not an attn chat",
                caller.session
            );
            return Err(refuse(CODE_NOT_FOUND, why).into());
        }
        self.require_chat_screen(profile.as_str(), module, screen)
            .await?;
        let subject = match &args.subject {
            Some(subject) => {
                self.require_subject_in_profile(profile.as_str(), subject)
                    .await?;
                Some(serde_json::from_str(subject.get())?)
            }
            None => None,
        };
        let card = ChatPlaceMessage {
            session_id: SessionID::new(caller.session),
            module: module.into(),
            screen: screen.into(),
            subject,
            text: args.text,
            by_agent: Some(true),
            ..ChatPlaceMessage::new()
        };
        Then::answer(&self.call::<_, ChatPlaceResult>(&ctx, card).await?)
    }

    async fn require_chat_screen(
        &self,
        profile: &str,
        module: &str,
        screen: &str,
    ) -> Result<(), HandlerError> {
        let source = self.running_module(profile, module).await?;
        let mut screens = source.manifest.screens.iter();
        let why = match screens.find(|found| found.name == screen) {
            Some(found) if found.place == Place::Chat => return Ok(()),
            Some(found) => format!(
                "the screen {module}/{screen} has place {}, and a card needs a screen with place chat",
                found.place.text()
            ),
            None => format!("the module {module} has no screen {screen}"),
        };
        Err(refuse(CODE_NOT_FOUND, why).into())
    }

    async fn require_subject_in_profile(
        &self,
        profile: &str,
        raw: &RawValue,
    ) -> Result<(), HandlerError> {
        let subject: Option<HashMap<String, Box<RawValue>>> =
            serde_json::from_str(raw.get()).map_err(|_| usage("{subject} is a JSON object"))?;
        let subject = subject.unwrap_or_default();
        for (key, article, named) in [
            ("ask", "an", Named::Ask),
            ("seed", "a", Named::Seed),
            ("bot", "a", Named::Bot),
        ] {
            let Some(value) = subject.get(key) else {
                continue;
            };
            let id: Option<String> = serde_json::from_str(value.get()).unwrap_or_default();
            let Some(id) = id.filter(|id| !id.is_empty()) else {
                let why = format!("{{subject}}'s {key} is the id of {article} {key}");
                return Err(usage(why).into());
            };
            let store = self.store.for_profile(profile);
            let found = match named {
                Named::Ask => match store.get_ask(&id).await {
                    Ok(stored) => self
                        .read_ask(stored)
                        .await
                        .is_ok_and(|shown| shown.shown_in(profile)),
                    Err(_) => false,
                },
                Named::Seed => self
                    .read_seed(&id)
                    .await
                    .is_ok_and(|(seed, _)| seed.profile_id == profile),
                Named::Bot => store
                    .bots()
                    .await
                    .is_ok_and(|bots| bots.iter().any(|bot| bot.id == id)),
            };
            if !found {
                let why = format!("your profile has no {key} {id}");
                return Err(refuse(CODE_NOT_FOUND, why).into());
            }
        }
        Ok(())
    }

    async fn place_chat_card(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatPlaceMessage,
    ) -> Result<ChatPlaceResult, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let subject = match &m.subject {
            Some(subject) => RawJson::new(golang::json(subject)?),
            None => RawJson::default(),
        };
        let card = Card {
            key: m.key.unwrap_or_default(),
            module: m.module,
            screen: m.screen,
            subject,
            text: m.text,
            by_agent: m.by_agent.unwrap_or_default(),
        };
        let id = chat.place(&ctx, m.session_id.as_str(), card).await?;
        Ok(ChatPlaceResult { id })
    }
}
