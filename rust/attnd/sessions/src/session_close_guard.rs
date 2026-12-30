//! Which sessions the user may not close.

use attn_foundation::command::refuse;
use attn_foundation::protocol::cli_text;
use attn_garden::crew::Member;
use attn_protocol::go_values::{REFUSAL_WRONG_STATE, STATE_PENDING_APPROVAL, STATE_WORKING};
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_base::crew::members::undeclared;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Why the session may not close: it is the chat of a bot or of a routine, or a member of the crew is in it.
    /// For a linked attnx family, every live member of the family must pass the close guards.
    pub async fn session_close_error(&self, session: &str) -> Result<(), PartError> {
        let main_id = self.store.family_main_session_id(session).await;
        let links = self.store.open_session_links_for_main(&main_id).await;
        if main_id == session && links.is_empty() {
            return self.session_close_error_single(session).await;
        }
        if self
            .store
            .across_profiles("check whether family main session is open for close guard")
            .session(&main_id)
            .await
            .is_some()
        {
            self.session_close_error_single(&main_id).await?;
        }
        for link in &links {
            self.session_close_error_single(&link.session_id).await?;
        }
        Ok(())
    }

    async fn session_close_error_single(&self, session: &str) -> Result<(), PartError> {
        self.bot_or_routine_chat_close_error(session).await?;
        let members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) if undeclared(&err) => return Ok(()),
            Err(err) => {
                self.logf(&format!(
                    "crew: refusing to close session {session} because its crew identity could not be read: {err}"
                ));
                return Err(
                    "crew roster is unavailable; try again before closing this session".into(),
                );
            }
        };
        let mut members = members.into_iter();
        match members.find(|member| member.binding_session == session) {
            Some(Member { name, .. }) => {
                Err(format!("{name} is protected from closing; ask {name} to close first").into())
            }
            None => Ok(()),
        }
    }

    async fn bot_or_routine_chat_close_error(&self, session: &str) -> Result<(), PartError> {
        if !self.bots_on() {
            return Ok(());
        }
        let id = session.to_string();
        let bot = self.store.bot_of_session(&id).await;
        let bot = bot.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bot of session {id}: {err}"));
            None
        });
        let refused = |refusal: String| Err(refuse(REFUSAL_WRONG_STATE, cli_text(&refusal)).into());
        if let Some(bot) = bot {
            return refused(format!(
                "{}'s chat closes only when the bot is removed: {{attn bot remove {}}}",
                bot.name, bot.id
            ));
        }
        let Some(chat) = self.routine_chat_of_session(&id).await else {
            return Ok(());
        };
        if !chat.removed {
            return refused(format!(
                "{}'s routine chat closes only after the routine is removed: {{attn routine remove {}}}",
                chat.name, chat.routine
            ));
        }
        if self.chat_works(&id).await || !self.open_workers_below(&id).await.is_empty() {
            return refused(format!(
                "{}'s routine chat closes only after its run has ended",
                chat.name
            ));
        }
        Ok(())
    }

    /// Whether the session has a turn under way, or waits for an approval in one.
    pub async fn chat_works(&self, session: &str) -> bool {
        let view = self.session_runtime_view(session).await;
        view.is_some_and(|view| {
            [STATE_WORKING, STATE_PENDING_APPROVAL].contains(&&*view.state.state)
        })
    }
}
