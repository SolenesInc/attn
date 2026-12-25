use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_documents::bot::Bot;
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::cli_text;
use attn_foundation::setting::{BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, parse_bool};
use attn_foundation::who::{MemberKey, Party};
use attn_garden::crew::Member;
use attn_harness::Error;
use attn_harness::harness::BotTold;
use attn_protocol::{PR, SessionID};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::Denied;
use attn_store::{AutomationDefinition, AutomationProvenanceRecord, RoutineChat};

use crate::daemon::Daemon;
use crate::sessions::CrewPriming;

/// The namespace of the crew's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/crew",
    "use attn crew commands to read or change crew in your profile",
);

impl Daemon {
    /// Starts the automations that wait for a review request. None runs yet.
    pub async fn observe_github_review_requests(&self, _: &str, _: &[PR], _: SystemTime) {}

    pub fn bots_on(&self) -> bool {
        let needed = [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED];
        needed
            .iter()
            .all(|setting| parse_bool(&self.setting(setting)))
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

    /// Whether the session is the chat of a routine, which outlives its tile while bots are on.
    pub async fn keeps_routine_chat(&self, session: &str) -> bool {
        self.bots_on() && self.routine_chat_of_session(session).await.is_some()
    }

    /// The member with this key. No crew is read yet.
    pub async fn crew_member(&self, _key: &str) -> Option<Member> {
        None
    }

    pub async fn crew_member_in(
        &self,
        _profile: &str,
        _named: &str,
    ) -> Result<Option<Member>, HandlerError> {
        Ok(None)
    }

    pub async fn crew_member_keyed(&self, _named: &str) -> Option<Member> {
        None
    }

    pub async fn crew_profile_id(&self, key: &MemberKey) -> String {
        let profile = self.store.crew_profile(key.as_str()).await;
        profile.unwrap_or_else(|err| {
            self.logf(&format!("crew: reading the profile of {key}: {err}"));
            String::new()
        })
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
}

/// The members and bots of a session. None is started yet, so a session has none.
impl Daemon {
    pub async fn bot_of_session(&self, _: &str) -> Option<Bot> {
        None
    }

    /// The bot that the session runs, as its own chat or for one of its routines.
    pub async fn bot_running(&self, session: &str) -> Option<Bot> {
        self.bot_of_session(session).await
    }

    pub async fn routine_of_session(&self, _: &str) -> Option<i64> {
        None
    }

    pub async fn bot_folder(&self, _: &Bot) -> String {
        String::new()
    }

    pub async fn bot_notes(
        &self,
        _: &CancelCtx,
        _session: &str,
        told: BotTold,
    ) -> (Vec<String>, BotTold) {
        (Vec::new(), told)
    }

    pub async fn crew_member_for_session(&self, _: &str) -> Option<Member> {
        None
    }

    pub async fn crew_charter_text(&self, _: &Member) -> String {
        String::new()
    }

    pub async fn crew_prime_for_session(
        &self,
        _session: &str,
        _agent_tools: bool,
    ) -> Result<Option<CrewPriming>, Error> {
        Ok(None)
    }
}

pub struct ScheduleSpec;

pub struct Provenance {
    pub superseded: bool,
    pub schedule: Option<ScheduleSpec>,
}

/// Crew, bots and automations. None runs yet.
impl Daemon {
    pub async fn settle_seen_bot_chats(&self) {}

    pub async fn live_session_of(&self, _: &Party) -> Option<SessionID> {
        None
    }

    pub fn automation_provenance(
        &self,
        _: &AutomationProvenanceRecord,
    ) -> Result<Provenance, Error> {
        Err(crate::daemon::not_converted("automations"))
    }

    pub fn automation_next_run(
        &self,
        _: &AutomationDefinition,
        _: &ScheduleSpec,
        _: SystemTime,
    ) -> Option<SystemTime> {
        None
    }

    pub async fn profile_chiefs(&self) -> HashMap<String, SessionID> {
        HashMap::new()
    }

    pub async fn crew_bound_sessions(&self) -> HashSet<SessionID> {
        HashSet::new()
    }
}

/// Members whose session ends. None is bound to a session yet.
impl Daemon {
    pub async fn crew_close(&self, _profile: &str, _member: &str) -> Result<(), Error> {
        Err(crate::daemon::not_converted("closing a crew member"))
    }

    pub async fn release_crew_binding_if_session(&self, _: &str) {}

    pub async fn release_exited_crew_binding(&self, _: &str) {}
}
