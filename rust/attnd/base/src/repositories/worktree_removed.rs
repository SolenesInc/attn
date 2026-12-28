use attn_machine::jobs::Job;
use serde::{Deserialize, Serialize};

pub const KIND: &str = "worktree_removed";

/// What the job that follows the removal of a worktree is told.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RemovedWorktree {
    /// The own id of the machine that had it, because the home can move before the job runs.
    pub machine: String,
    pub main_repo: String,
    pub path: String,
    pub branch: String,
    /// Those that the worktree belonged to. Empty when it was nobody's.
    pub profiles: Vec<String>,
    /// Those that were worked on in it. None when nobody could be asked yet.
    pub seeds: Option<Vec<String>>,
    pub note: String,
    /// Who deleted it. "" for attn.
    pub by: String,
}

pub fn profiles_of(job: &Job) -> Vec<String> {
    let removed: RemovedWorktree = job.decode_payload().unwrap_or_default();
    removed.profiles
}
