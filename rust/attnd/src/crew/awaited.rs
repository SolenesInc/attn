use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_documents::bot::Bot;
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::cli_text;
use attn_harness::harness::BotTold;
use attn_protocol::{Ask, PR, SessionID};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::Denied;
use attn_store::{AutomationRun, RoutineChat, StoredBot};

use crate::daemon::Daemon;

/// The namespace of the crew's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/crew",
    "use attn crew commands to read or change crew in your profile",
);

impl Daemon {
    /// Writes on the seed of a run how the run ended. No run is started yet, so only one that the Go daemon left has a seed.
    pub async fn record_automation_outcome(
        &self,
        run: &AutomationRun,
        _comment: &str,
    ) -> Result<(), HandlerError> {
        let seed = run.seed_id.trim();
        if seed.is_empty() {
            return Ok(());
        }
        Err(format!("the outcome of a run is not written on its seed {seed} yet").into())
    }

    /// Starts the chat of a new bot in its folder, and adds the bot with it. This daemon starts no chat yet.
    pub async fn start_bot_chat(&self, _bot: &Bot, _folder: &str) -> Result<(), HandlerError> {
        Err("no chat runs in this daemon yet".into())
    }

    /// Starts the automations that wait for a review request. None runs yet.
    pub async fn observe_github_review_requests(&self, _: &str, _: &[PR], _: SystemTime) {}

    /// Starts what the automations missed while the home was away. None runs yet.
    pub async fn recover_automations(&self, _: &CancelCtx) {}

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

    /// Whether the session is the chat of a routine, which outlives its tile while bots are on.
    /// The bots by the sessions of their chats.
    pub async fn bots_by_session(&self) -> HashMap<String, String> {
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read every bot: {err}"));
            Vec::new()
        });
        let chats = bots
            .into_iter()
            .map(|StoredBot { bot, .. }| (bot.session_id, bot.id));
        chats.collect()
    }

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
        })
    }

    pub async fn same_bot_runs(&self, one: &str, other: &str) -> bool {
        let bot = self.bot_running(one).await.map(|bot| bot.id);
        bot.is_some() && bot == self.bot_running(other).await.map(|bot| bot.id)
    }

    /// Shows the ask in the chat of the bot that asked. No chat runs yet, so no bot asks.
    pub async fn place_bot_question(&self, _bot: &Bot, _asked: &Ask) {}
}

/// The members and bots of a session. None is started yet, so a session has none.
impl Daemon {
    pub async fn routine_of_session(&self, _: &str) -> Option<i64> {
        None
    }

    pub async fn bot_notes(
        &self,
        _: &CancelCtx,
        _session: &str,
        told: BotTold,
    ) -> (Vec<String>, BotTold) {
        (Vec::new(), told)
    }
}

/// Crew, bots and automations. None runs yet.
impl Daemon {
    pub async fn settle_seen_bot_chats(&self) {}

    pub async fn crew_bound_sessions(&self) -> HashSet<SessionID> {
        self.crew_members_by_session().await.into_keys().collect()
    }
}
