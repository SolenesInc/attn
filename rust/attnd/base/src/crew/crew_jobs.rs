//! The jobs that finish a change of the crew, and what each is told.

use attn_machine::jobs::Job;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MEMBER_RETIRED_KIND: &str = "crew_member_retired";
pub const HOME_MOVE_KIND: &str = "crew_home_move";
pub const RUN_ENDED_KIND: &str = "automation_run_ended";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RetiredMember {
    pub profile: String,
    pub member: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeMove {
    pub profile: String,
    pub member: String,
    /// The home that the member's record names, and the same folder without links.
    pub previous: String,
    pub source: String,
    /// An empty folder until the files are there.
    pub home: String,
    /// The name that the member gets with the move.
    pub renamed: Option<String>,
}

/// An automation's run that failed or was cancelled.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EndedRun {
    pub profile: String,
    pub run: String,
    pub comment: String,
    /// Why it did not start, for the chat of a bot whose routine it is.
    pub not_started: Option<String>,
}

pub fn is_crew_job(kind: &str) -> bool {
    matches!(kind, MEMBER_RETIRED_KIND | HOME_MOVE_KIND | RUN_ENDED_KIND)
}

pub fn profiles_of(job: &Job) -> Vec<String> {
    let payload: Value = job.decode_payload().unwrap_or_default();
    let profile = payload["profile"].as_str().unwrap_or_default();
    match profile {
        "" => Vec::new(),
        profile => vec![profile.into()],
    }
}
