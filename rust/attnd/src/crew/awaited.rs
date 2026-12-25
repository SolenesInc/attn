use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_documents::bot::Bot;
use attn_foundation::who::Party;
use attn_garden::crew::Member;
use attn_harness::Error;
use attn_harness::harness::BotTold;
use attn_protocol::{PR, SessionID};
use attn_rt::CancelCtx;
use attn_store::{AutomationDefinition, AutomationProvenanceRecord};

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
    pub async fn crew_member(&self, key: &str) -> Result<Member, Error> {
        Err(format!("no crew member {key} is kept here").into())
    }

    pub async fn crew_close(&self, _profile: &str, _member: &str) -> Result<(), Error> {
        Err(crate::daemon::not_converted("closing a crew member"))
    }

    /// Refuses the user's close of a session that a member, a bot or a routine lives in.
    pub async fn session_close_error(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }

    pub async fn release_crew_binding_if_session(&self, _: &str) {}

    pub async fn release_exited_crew_binding(&self, _: &str) {}
}
