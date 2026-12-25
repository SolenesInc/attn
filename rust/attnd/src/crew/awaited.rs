use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_foundation::who::Party;
use attn_harness::Error;
use attn_protocol::SessionID;
use attn_store::{AutomationDefinition, AutomationProvenanceRecord};

use crate::daemon::Daemon;

/// The namespace of the crew's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/crew",
    "use attn crew commands to read or change crew in your profile",
);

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
