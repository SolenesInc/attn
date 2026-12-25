use std::sync::Arc;

use attn_foundation::protocol::cli_text;
use attn_foundation::who::Actor;
use attn_garden::profiles::Placement;
use attn_harness::harness::{Adoption, Receipt};
use attn_store::{SessionClose, StoreError, StoredBot};

use super::harness_events::refused;
use super::session_close::SessionTeardown;
use crate::daemon::websocket::WsClient;
use crate::daemon::{COMMANDS_INSTEAD, Daemon};

impl Daemon {
    /// Why the session may not close: it is the chat of a bot or of a routine. Go protects the members of the crew too,
    /// once their collection is declared, and this daemon does not declare it yet.
    pub async fn session_close_error(&self, session: &str) -> Result<(), String> {
        if !self.bots_on() {
            return Ok(());
        }
        let session = session.to_string();
        let bot = self.store.bot_of_session(&session).await;
        let bot = bot.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bot of session {session}: {err}"));
            None
        });
        if let Some(StoredBot { bot, .. }) = bot {
            let refusal = format!(
                "{}'s chat closes only when the bot is removed: {{attn bot remove {}}}",
                bot.name, bot.id
            );
            return Err(cli_text(&refusal).into_owned());
        }
        let Some(chat) = self.routine_chat_of_session(&session).await else {
            return Ok(());
        };
        if chat.removed {
            return Ok(());
        }
        let refusal = format!(
            "{}'s routine chat closes only after the routine is removed: {{attn routine remove {}}}",
            chat.name, chat.routine
        );
        Err(cli_text(&refusal).into_owned())
    }

    pub async fn begin_session_close_as_user(
        self: &Arc<Self>,
        session: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, String> {
        if let Err(err) = self.session_close_error(session).await {
            self.logf(&format!(
                "refusing to close protected session {session}: {err}"
            ));
            return Err(err);
        }
        self.begin_session_close(session, closed, client).await
    }

    /// Starts what shows the session's conversation again, focused, and beside the placement when there is one. Only a
    /// session that `hidden` names needs it.
    pub async fn show_hidden(
        self: &Arc<Self>,
        session: &str,
        _beside: Option<Placement>,
    ) -> Result<(), StoreError> {
        Err(StoreError::new(format!("session {session} is not hidden")))
    }

    pub async fn placement_beside(&self, session: &str) -> Option<Placement> {
        match self.store.session_placement(session).await {
            Ok(placement) => placement,
            Err(err) => {
                self.logf(&format!(
                    "reading the placement of session {session}: {err}"
                ));
                None
            }
        }
    }

    /// The key that orders a client's commands about the session.
    pub fn session_order(&self, session: &str) -> String {
        let primary = self.terminals.of(session).into_iter().next();
        primary.unwrap_or_else(|| format!("session/{session}"))
    }

    /// Ends the terminals of a session whose folder goes, and closes it for the user. An agent is not drained first, because
    /// none runs here yet.
    pub async fn close_session_of_deleted_worktree(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<(), String> {
        let terminals = self.terminals.of(id);
        if let Err(err) = self.terminate_session_runtime_checked(id, &terminals).await {
            self.logf(&format!(
                "session teardown failed for {id}: requested=SIGTERM error={err}"
            ));
        }
        let closed = SessionClose {
            by: Some(Actor::USER),
            reason: "worktree deleted".into(),
            ..SessionClose::default()
        };
        let teardown = self.begin_session_close(id, closed, None).await?;
        self.finish_session_close(teardown).await;
        Ok(())
    }

    /// Whether an adapter of the harness does not know yet that its program is installed. None for a harness that this
    /// daemon does not know, as it knows none yet.
    #[expect(dead_code, reason = "no launch of an agent is converted")]
    pub async fn harness_checking(&self, _: &str) -> Option<bool> {
        None
    }
}

impl Daemon {
    /// Takes in a conversation that the harness's server started beside one of a session.
    pub async fn adopt_server_conversation(&self, adoption: &Adoption) -> Option<Receipt> {
        let refusal = format!(
            "adopting conversation {} is not converted: {COMMANDS_INSTEAD}",
            adoption.conversation
        );
        Some(refused(refusal.into()))
    }

    /// Gives a linked harness the session's new name.
    pub async fn link_renamed(&self, _session: &str, _label: &str) {}
}
