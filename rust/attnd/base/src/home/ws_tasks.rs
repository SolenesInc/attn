use attn_machine::jobs::Job;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::monitor::title::KIND as SESSION_TITLE_KIND;

/// Whose job it is, as the fact of its change carries it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JobOwners {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    /// Of some profile, even when no longer known which.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub profile_owned: bool,
}

/// The session or other thing that a job is about.
pub fn job_subject(job: &Job) -> String {
    if job.kind == SESSION_TITLE_KIND {
        let payload: Value = job.decode_payload().unwrap_or_default();
        if let Some(session) = payload["session_id"].as_str().filter(|id| !id.is_empty()) {
            return session.into();
        }
    }
    job.unique_key.clone()
}
