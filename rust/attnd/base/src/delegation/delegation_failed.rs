use attn_machine::jobs::Job;
use serde::{Deserialize, Serialize};

pub const KIND: &str = "delegation_failed";

/// What the job that tells of a failed delegation is told.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FailedDelegation {
    pub operation_id: String,
    pub profile_id: String,
    /// The agent ended before its first turn, which its seed tells already.
    pub exited: bool,
    /// The user closed the agent while it started, and the chat above it knows.
    pub closed_by_user: bool,
}

pub fn profile_of(job: &Job) -> String {
    let failed: FailedDelegation = job.decode_payload().unwrap_or_default();
    failed.profile_id
}
