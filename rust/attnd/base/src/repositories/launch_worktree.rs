use attn_machine::jobs::Job;
use attn_protocol::LaunchStep;
use attn_rt::gojson::is_default;
use serde::{Deserialize, Serialize};

/// What a launch did for its worktree so far. The stored launch request holds it, so that a retry continues from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchedWorktree {
    #[serde(skip_serializing_if = "is_default")]
    pub main_repo: String,
    #[serde(skip_serializing_if = "is_default")]
    pub starting_from: String,
    /// Where it was about to be made.
    #[serde(skip_serializing_if = "is_default")]
    pub planned: String,
    #[serde(skip_serializing_if = "is_default")]
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub branch: String,
    #[serde(skip_serializing_if = "is_default")]
    pub branch_made_at: String,
    #[serde(skip_serializing_if = "is_default")]
    pub branch_existed: bool,
    /// The branch had a worktree already, which is not the launch's.
    #[serde(skip_serializing_if = "is_default")]
    pub shared: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub put_back: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub before_create: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub providers: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub after_create: Vec<String>,
}

pub const DROPPED_KIND: &str = "launch_dropped";

/// What the job that follows a dropped launch is told.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DroppedLaunch {
    /// The own id of the machine that dropped it, because the home can move before the job runs.
    pub machine: String,
    pub session: String,
    pub profile: String,
    /// Where the launch made its worktree. Empty for the machine that dropped it.
    pub host: String,
    pub worktree: LaunchedWorktree,
}

pub fn profiles_of_dropped(job: &Job) -> Vec<String> {
    let dropped: DroppedLaunch = job.decode_payload().unwrap_or_default();
    Some(dropped.profile)
        .filter(|profile| !profile.is_empty())
        .into_iter()
        .collect()
}

/// One step that a launch takes for its worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeStep {
    ReadRepository,
    BeforeCreate(String),
    Make,
    AfterCreate(String),
}

pub fn step(
    kind: attn_protocol::LaunchStepKind,
    label: String,
    does: WorktreeStep,
) -> (LaunchStep, WorktreeStep) {
    let step = LaunchStep {
        kind,
        label,
        ..LaunchStep::default()
    };
    (step, does)
}
