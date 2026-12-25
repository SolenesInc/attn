use attn_documents::bot::{self, Bot};
use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::setting::{BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, parse_bool};

use crate::daemon::Daemon;

pub(super) const BOT_NOT_FOUND: &str = "not_found";
pub(super) const BOTS_MODULE: &str = "bots";
pub(super) const BOT_CHANGE_SCREEN: &str = "change";

impl Daemon {
    /// Why bots are off: one of the settings that they need is.
    pub(super) fn bots_refusal(&self) -> Result<(), HandlerError> {
        let needed = [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED];
        let off = needed
            .iter()
            .find(|setting| !parse_bool(&self.setting(setting)));
        off.map_or(Ok(()), |setting| Err(setting.refusal().into()))
    }

    pub fn bots_on(&self) -> bool {
        self.bots_refusal().is_ok()
    }

    /// The bot of the profile that a name or an id means.
    pub(super) async fn bot_named(&self, profile: &str, named: &str) -> Result<Bot, HandlerError> {
        let bots = self.store.for_profile(profile).bots().await?;
        let bots: Vec<Bot> = bots.into_iter().map(|bot| bot.bot).collect();
        let unknown = || {
            let why = format!("this profile has no bot {}", named.trim());
            refuse(BOT_NOT_FOUND, why).into()
        };
        bot::resolve(named, &bots).cloned().ok_or_else(unknown)
    }

    pub async fn bot_of_session(&self, session: &str) -> Option<Bot> {
        let bot = self.store.bot_of_session(&session.to_string()).await;
        let bot = bot.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bot of session {session}: {err}"));
            None
        });
        bot.map(|bot| bot.bot)
    }
}
