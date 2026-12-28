/// How and for whom a worktree is removed.
#[derive(Debug, Clone, Default)]
pub struct DeleteOptions {
    /// What the sweep log says was done. "" for a delete that the user asked for.
    pub action: String,
    pub reason: String,
    /// The token of the unfinished changes that the user approved to be saved.
    pub save_changes: String,
    pub save_unfinished: bool,
    pub requester: String,
    /// Who deletes it. "" for attn.
    pub by: String,
    pub close_sessions: bool,
}

/// A worktree that somebody asks for.
#[derive(Debug, Clone, Default)]
pub struct WorktreeRequest {
    pub main_repo: String,
    pub branch: String,
    pub starting_from: String,
    /// The branch is there already, here or on a remote.
    pub existing: bool,
    pub fetch: bool,
    /// "" for the usual folder.
    pub requested_path: String,
    pub recovering: bool,
    /// Why git locks the worktree while it is made. "" leaves it unlocked.
    pub lock: String,
}
