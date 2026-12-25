use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::cli_text;
use attn_protocol::SessionID;
use attn_protocol::go_values::REFUSAL_NOT_FOUND;
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::Denied;
use attn_store::{BotChange, RoutineChat};

use super::automation_provenance::automation_provenance;
use super::bots::ChangedBot;
use super::routines::{RoutineChange, RoutineScope};
use crate::daemon::Daemon;

/// The namespace of the crew's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/crew",
    "use attn crew commands to read or change crew in your profile",
);

impl Daemon {
    /// Whether the run that started the session belongs in the queue of the automations.
    pub async fn session_in_automations_queue(&self, session: &str) -> bool {
        let id = &session.to_string();
        let latest = self
            .store
            .latest_automation_provenance_record_for_session(id);
        let record = latest.await.unwrap_or_else(|err| {
            self.logf(&format!(
                "load automation provenance for session {session}: {err}"
            ));
            None
        });
        let Some(record) = record else {
            return false;
        };
        let (_, spec, read) = automation_provenance(&record);
        if let Err(err) = read {
            self.logf(&format!(
                "automation provenance for session {session}: {err}"
            ));
        }
        spec.runs_in_automations_queue()
    }

    /// Whether the user looks at the bot's chat now. No chat runs yet, so nobody does.
    pub fn bot_chat_seen(&self, _session: &str) -> bool {
        false
    }

    /// Names the bot or the routine whose chat the session is, or answers with nothing when it is neither's.
    pub async fn rename_bot_or_routine_of(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        name: &str,
        by: &str,
    ) -> Option<Result<(), HandlerError>> {
        if let Some(bot) = self.bot_of_session(session).await {
            let change = ChangedBot {
                stored: BotChange {
                    name: Some(name.into()),
                    ..BotChange::default()
                },
                model: String::new(),
                effort: String::new(),
                from: SessionID::default(),
            };
            let named = self.set_bot(&bot.profile_id, &bot.id, change).await;
            return Some(named.map(drop));
        }
        let chat = self.routine_chat_of_session(session).await?;
        let scope = RoutineScope {
            by: by.into(),
            ..RoutineScope::of_app(&chat.profile_id)
        };
        let change = RoutineChange {
            name: Some(name.into()),
            ..RoutineChange::default()
        };
        let routine = self.routine_by_id(&chat.profile_id, chat.routine, false);
        Some(match routine.await {
            Ok(routine) => self
                .set_routine(ctx, &scope, routine, change)
                .await
                .map(drop),
            Err(err) => Err(err),
        })
    }

    pub async fn routine_chat_of_session(&self, session: &str) -> Option<RoutineChat> {
        let chat = self
            .store
            .routine_chat_of_session(&session.to_string())
            .await;
        chat.unwrap_or_else(|err| {
            self.logf(&format!(
                "routines: read the routine of session {session}: {err}"
            ));
            None
        })
    }

    /// The bots by the sessions of their chats.
    pub async fn bots_by_session(&self) -> HashMap<String, String> {
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read every bot: {err}"));
            Vec::new()
        });
        let chats = bots.into_iter().map(|bot| (bot.session_id, bot.id));
        chats.collect()
    }

    /// Whether the session is the chat of a routine, which outlives its tile while bots are on.
    pub async fn keeps_routine_chat(&self, session: &str) -> bool {
        self.bots_on() && self.routine_chat_of_session(session).await.is_some()
    }

    /// Go's requireCrewRequestInProfile: refuses a request that names another profile, a session of one, or a member of one.
    pub async fn require_crew_request(
        &self,
        selected: &str,
        profile: Option<&str>,
        session: Option<&str>,
        named: &str,
    ) -> Result<(), Denied> {
        self.require_client_profile(selected, profile.unwrap_or_default())
            .await?;
        self.require_session_in_profile(selected, session.unwrap_or_default())
            .await?;
        self.require_crew_request_in_profile(selected, named).await
    }

    /// A member of no profile is refused by the command itself.
    pub async fn require_crew_request_in_profile(
        &self,
        selected: &str,
        named: &str,
    ) -> Result<(), Denied> {
        let named = named.trim();
        if named.is_empty() || matches!(self.crew_member_in(selected, named).await, Ok(Some(_))) {
            return Ok(());
        }
        let elsewhere = self.crew_member_keyed(named).await;
        if !elsewhere
            .is_some_and(|member| !member.profile_id.is_empty() && member.profile_id != selected)
        {
            return Ok(());
        }
        let profile = self.store.get_profile(selected).await;
        let profile = profile.map(|profile| profile.name).unwrap_or_default();
        let profile = if profile.is_empty() {
            selected
        } else {
            &profile
        };
        Err(Denied {
            reason: cli_text(&format!(
                "no crew member named {} in profile {}; {{attn crew list}} names the roster",
                quote(named),
                quote(profile)
            ))
            .into_owned(),
            refusal: Some(REFUSAL_NOT_FOUND),
        })
    }

    pub async fn same_bot_runs(&self, one: &str, other: &str) -> bool {
        let bot = self.bot_running(one).await.map(|bot| bot.id);
        bot.is_some() && bot == self.bot_running(other).await.map(|bot| bot.id)
    }

    pub async fn routine_of_session(&self, session: &str) -> Option<i64> {
        let chat = self.routine_chat_of_session(session).await;
        chat.map(|chat| chat.routine)
    }

    pub async fn crew_bound_sessions(&self) -> HashSet<SessionID> {
        self.crew_members_by_session().await.into_keys().collect()
    }
}
