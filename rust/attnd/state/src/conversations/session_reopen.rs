use attn_git::git::WorktreeEntry;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BranchState {
    Local,
    RemoteOnly,
    #[default]
    Gone,
    Merged,
}

/// What a repository knows of the branch of a session.
#[derive(Debug, Clone, Default)]
pub struct BranchInspection {
    pub state: BranchState,
    pub remote: String,
    pub already_checked_out: bool,
    pub repo_missing: bool,
    pub stale_registration: bool,
    pub registered: Vec<String>,
    pub missing_elsewhere: Vec<WorktreeEntry>,
}
