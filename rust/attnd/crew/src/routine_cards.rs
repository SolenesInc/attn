use std::sync::Arc;

use attn_documents::bot;
use attn_documents::bot::{Bot, Maker};
use attn_foundation::command::HandlerError;
use attn_harness::chatlog::{CARD_ENTRY, Data, Kind, NEWEST};
use attn_protocol::{ChatPlaceMessage, ChatPlaceResult, SessionID, SessionState};
use attn_rt::{CancelCtx, gojson};
use attn_session_monitor::{Cause, Change, Origin, STATE_SOURCE_LINK};
use attn_store::{AutomationDefinition, AutomationRun};
use serde_json::{Map, Value, json};

use crate::automations_definitions::AutomationChange;
use crate::bots::{BOT_CHANGE_SCREEN, BOT_RUN_SCREEN, BOTS_MODULE};
use crate::prelude::*;
use crate::routines::{home_zone, spec_of};
use attnd_base::crew::failed;
use attnd_base::crew::routine_cards::could_not_finish;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const ROUTINE_CHANGE: &str = "routine";

pub(super) const ROUTINE_CHANGE_CARDS: &str = "routine/";

pub(super) const ROUTINE_RUN_CARDS: &str = "run/";

pub(super) const UNSTARTED_RUN_CARDS: &str = "run-not-started/";

const STARTED_THE_WAIT: &str = "started_the_wait";

pub(super) fn routine_change_cards_of(routine: i64) -> String {
    format!("{ROUTINE_CHANGE_CARDS}{routine}/")
}

/// Why a run has no result.
pub(super) enum RunFailure {
    NotStarted(String),
    CouldNotFinish(String),
}

/// A card that the module of the bots draws in a bot's chat.
pub(super) struct BotCard {
    pub screen: &'static str,
    /// Empty for a card that is placed once.
    pub key: String,
    pub subject: Value,
    pub text: String,
    /// The bot shows it to the user, and it is no record of attn's.
    pub by_agent: bool,
}

/// What was done to a routine, with its title, or none when it is as it was.
fn change_of(
    before: Option<&AutomationDefinition>,
    after: &AutomationDefinition,
) -> Option<(&'static str, &'static str)> {
    match before {
        None => Some(("made", "Made")),
        Some(before) if before.revision == after.revision => None,
        _ if after.deleted_at.is_some() => Some(("removed", "Removed")),
        Some(before) if before.deleted_at.is_some() => Some(("restored", "Restored")),
        Some(_) => Some(("changed", "Changed")),
    }
}

#[methods]
impl Daemon {
    pub(super) async fn change_author_of(&self, bot: &Bot, session: &str) -> Maker {
        if session.is_empty() {
            return Maker::User;
        }
        match self.bot_running(session).await {
            Some(running) if running.id == bot.id => Maker::Bot,
            _ => Maker::Agent,
        }
    }

    pub(super) async fn place_routine_change(
        self: &Arc<Self>,
        before: Option<&AutomationDefinition>,
        after: &AutomationDefinition,
        made: &AutomationChange,
    ) {
        let bot = spec_of(&after.spec_json).bot;
        let Some((change, title)) = change_of(before, after).filter(|_| !bot.is_empty()) else {
            return;
        };
        let placed = async {
            let Some(bot) = self.bot_with_id(&bot).await? else {
                return Ok(());
            };
            let by = self.change_author_of(&bot, made.by.as_str()).await;
            let card = BotCard {
                screen: BOT_CHANGE_SCREEN,
                key: format!("{}{}", routine_change_cards_of(after.id), after.revision),
                subject: json!({
                    "bot": bot.id, "what": ROUTINE_CHANGE, "routine": after.id, "name": after.name,
                    "change": change, "version": after.revision, "by": by.as_str(),
                    "reverted": made.reverted,
                }),
                text: format!("{title} the routine {}", after.name),
                by_agent: false,
            };
            self.place_bot_card(&bot, card).await
        };
        if let Err(err) = placed.await {
            let (id, revision) = (after.id, after.revision);
            self.logf(&format!(
                "routines: place the card of revision {revision} of {id}: {err}"
            ));
        }
    }

    pub(super) async fn place_bot_card(
        self: &Arc<Self>,
        bot: &Bot,
        card: BotCard,
    ) -> Result<(), HandlerError> {
        let card = ChatPlaceMessage {
            session_id: SessionID::new(&bot.session_id),
            key: Some(card.key).filter(|key| !key.is_empty()),
            module: BOTS_MODULE.into(),
            screen: card.screen.into(),
            subject: Some(card.subject),
            text: card.text,
            by_agent: Some(card.by_agent),
            ..ChatPlaceMessage::new()
        };
        let ctx = CancelCtx::background();
        self.call::<_, ChatPlaceResult>(&ctx, card).await?;
        Ok(())
    }

    /// Tells the bot's chat that a run of its routine could not start.
    pub(super) async fn routine_run_failed_to_start(
        self: &Arc<Self>,
        run: &AutomationRun,
        why: &str,
    ) -> Result<(), HandlerError> {
        let store = self.store.for_profile(&run.profile_id);
        let definition = store
            .automation_definition_including_deleted(run.definition_id)
            .await?;
        let Some(definition) = definition.filter(|_| self.bots_on()) else {
            return Ok(());
        };
        let bot = spec_of(&definition.spec_json).bot;
        let Some(bot) = self.bot_with_id(&bot).await? else {
            return Ok(());
        };
        let Some(current) = store.automation_run(&run.id).await? else {
            return Ok(());
        };
        self.announce_failed_run(
            &bot,
            &definition,
            &current,
            RunFailure::NotStarted(why.into()),
        )
        .await
    }

    pub(super) async fn announce_failed_run(
        self: &Arc<Self>,
        bot: &Bot,
        definition: &AutomationDefinition,
        run: &AutomationRun,
        failure: RunFailure,
    ) -> Result<(), HandlerError> {
        let session = &bot.session_id;
        let (due, home) = (self.routine_run_due(run).await, home_zone().await);
        let (id, name) = (&run.id, &definition.name);
        let mut subject = json!({
            "bot": bot.id, "routine": definition.id, "name": name, "run": id, "at": home.rfc3339(due),
        });
        let not_started = matches!(failure, RunFailure::NotStarted(_));
        let (cards, line) = match failure {
            RunFailure::NotStarted(why) => {
                let view = self.session_runtime_view(session).await;
                let rested = view.is_some_and(|view| view.record.core.state == SessionState::Idle);
                subject["not_started"] = true.into();
                subject[STARTED_THE_WAIT] = rested.into();
                let line = format!("did not start: {}", bot::first_line(&why));
                subject["error"] = why.into();
                (UNSTARTED_RUN_CARDS, line)
            }
            RunFailure::CouldNotFinish(why) => {
                subject["line"] = why.clone().into();
                if self
                    .store
                    .for_profile(&run.profile_id)
                    .session(run.session_id.as_str())
                    .await
                    .is_some()
                {
                    subject["session"] = run.session_id.as_str().into();
                }
                (ROUTINE_RUN_CARDS, why)
            }
        };
        let card = BotCard {
            screen: BOT_RUN_SCREEN,
            key: format!("{cards}{id}"),
            subject,
            text: format!("{name} · {} · {line}", home.clock(due)),
            by_agent: false,
        };
        self.place_bot_card(bot, card)
            .await
            .map_err(|err| failed(&format!("place the card of the failed run {id}"), err))?;
        self.keep_bot_row(bot).await;
        if not_started
            && self
                .show_routine_start(session, SessionState::WaitingInput, id)
                .await
        {
            return Ok(());
        }
        if let Err(err) = self.monitor_command(session, "surface", None, "").await {
            let name = &bot.name;
            self.logf(&format!(
                "routines: open the turn of {name} for the failed run {id}: {err}"
            ));
        }
        Ok(())
    }

    async fn show_routine_start(
        self: &Arc<Self>,
        bot_chat: &str,
        state: SessionState,
        detail: &str,
    ) -> bool {
        let change = Change {
            origin: Origin {
                source: STATE_SOURCE_LINK.into(),
                detail: detail.into(),
                ..Origin::default()
            },
            ..Change::new(state, Cause::RoutineStart)
        };
        self.apply_state(bot_chat, change).await
    }

    /// Rests the bot that waits for the user since a run did not start.
    pub(super) async fn routine_agent_started(self: &Arc<Self>, routine_chat: &str) {
        let Some(bot) = self.bot_running(routine_chat).await else {
            return;
        };
        let session = &bot.session_id;
        let view = self.session_runtime_view(session).await;
        if !view.is_some_and(|view| view.record.core.state == SessionState::WaitingInput) {
            return;
        }
        match self.waits_since_unstarted_run(session).await {
            Ok(true) => {
                self.show_routine_start(session, SessionState::Idle, routine_chat)
                    .await;
            }
            Ok(false) => {}
            Err(err) => {
                let name = &bot.name;
                self.logf(&format!("routines: read why {name} waits: {err}"));
            }
        }
    }

    async fn waits_since_unstarted_run(&self, session: &str) -> Result<bool, HandlerError> {
        let chat = self.open_chat_log().await?.chat(session);
        let cards = format!("{CARD_ENTRY}{UNSTARTED_RUN_CARDS}");
        let cards = chat.entries_with_prefix(&cards).await?.entries;
        for entry in cards.iter().rev() {
            let Data::Card(card) = &*entry.data else {
                continue;
            };
            let subject: Map<String, Value> = gojson::parse(card.subject.text().as_bytes())
                .map_err(|err| failed(&format!("read the card {}", entry.id), err.into()))?;
            if subject.get(STARTED_THE_WAIT) != Some(&Value::Bool(true)) {
                continue;
            }
            let talk = [Kind::User, Kind::Attn, Kind::Assistant, Kind::Call];
            if chat.count(entry.seq, NEWEST, &talk).await? > 0 {
                return Ok(false);
            }
            let ends = chat.ends(entry.seq).await?.entries;
            let failed = ends.iter().any(
                |ended| matches!(&*ended.data, Data::End(end) if could_not_finish(&end.outcome)),
            );
            return Ok(!failed);
        }
        Ok(false)
    }
}
