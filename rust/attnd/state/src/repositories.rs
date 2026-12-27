pub mod github_hosts;
pub mod pr_details;
pub mod repository_resolve;
pub mod session_pull_request_refresh;
pub mod worktree_surface;

use std::sync::Arc;

use attn_git::git::CloneIndex;

/// What this feature keeps while the daemon runs.
pub struct Repositories {
    pub git: attn_git::git_executor::GitExecutor,
    /// The checkouts of this machine, as the last scan found them.
    pub clones: CloneIndex,
    pub scans: repository_resolve::RepositoryScans,
    pub session_directories: worktree_surface::SessionDirectories,
    pub worktree_creators: worktree_surface::WorktreeCreators,
    pub maintenance: Arc<attn_git::worktree_maintenance::WorktreeMaintenance>,
    pub checkouts: Arc<attn_git::checkout_coordinator::CheckoutCoordinator>,
    /// What the last daemon left halfway, from its claim at the start until recovery settles it.
    pub leftover_saves: parking_lot::Mutex<Vec<attn_store::SavedCheckout>>,
    pub github: github_hosts::GitHub,
    /// Held through a refresh of the sessions' pull requests, so that one runs at a time.
    pub session_pull_requests: session_pull_request_refresh::RefreshMemory,
}

impl Default for Repositories {
    fn default() -> Repositories {
        Repositories {
            git: attn_git::git_executor::GitExecutor::new(attn_git::git_executor::PRODUCTION),
            clones: CloneIndex::default(),
            scans: Default::default(),
            session_directories: Default::default(),
            worktree_creators: Default::default(),
            maintenance: Default::default(),
            checkouts: Default::default(),
            leftover_saves: Default::default(),
            github: Default::default(),
            session_pull_requests: Default::default(),
        }
    }
}
