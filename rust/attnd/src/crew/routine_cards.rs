use attn_documents::bot::{Bot, Maker};
use attn_foundation::command::HandlerError;
use attn_protocol::ChatPlaceMessage;
use attn_store::AutomationDefinition;
use serde_json::{Value, json};

use super::automations_definitions::AutomationChange;
use super::bots::{BOT_CHANGE_SCREEN, BOTS_MODULE};
use super::routines::spec_of;
use crate::daemon::Daemon;

const ROUTINE_CHANGE: &str = "routine";
const ROUTINE_CHANGE_CARDS: &str = "routine/";

/// A card that the module of the bots draws in a bot's chat.
pub(super) struct BotCard {
    pub screen: &'static str,
    /// Empty for a card that is placed once.
    pub key: String,
    pub subject: Value,
    pub text: String,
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
        &self,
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
            let by = self.change_author_of(&bot, &made.by).await;
            let card = BotCard {
                screen: BOT_CHANGE_SCREEN,
                key: format!("{ROUTINE_CHANGE_CARDS}{}/{}", after.id, after.revision),
                subject: json!({
                    "bot": bot.id, "what": ROUTINE_CHANGE, "routine": after.id, "name": after.name,
                    "change": change, "version": after.revision, "by": by.as_str(),
                    "reverted": made.reverted,
                }),
                text: format!("{title} the routine {}", after.name),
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
        &self,
        bot: &Bot,
        card: BotCard,
    ) -> Result<(), HandlerError> {
        self.place_chat_card(ChatPlaceMessage {
            session_id: bot.session_id.clone(),
            key: Some(card.key).filter(|key| !key.is_empty()),
            module: BOTS_MODULE.into(),
            screen: card.screen.into(),
            subject: Some(card.subject),
            text: card.text,
            ..ChatPlaceMessage::new()
        })
        .await
    }
}
