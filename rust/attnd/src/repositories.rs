//! Git, worktrees, checkouts and pull requests.

pub mod checkout_coordinator;
pub mod commands_pr;
pub mod elsewhere;
pub mod git_executor;
pub mod github_hosts;
pub mod github_polling;
pub mod machine_pick;
pub mod native_build_cache;
pub mod pr_details;
pub mod repository_machine;
pub mod repository_places;
pub mod repository_resolve;
pub mod session_pull_request_refresh;
pub mod session_pull_requests;
pub mod worktree_maintenance;
pub mod worktree_registry;
pub mod worktree_removal_policy;
pub mod worktree_sweep;
pub mod worktree_sweep_policy;
pub mod ws_pr;

use attn_git::git::CloneIndex;

/// What this feature keeps while the daemon runs.
pub struct Repositories {
    pub git: git_executor::GitExecutor,
    /// The checkouts of this machine, as the last scan found them.
    pub clones: CloneIndex,
    pub github: github_hosts::GitHub,
    /// Held through a refresh of the sessions' pull requests, so that one runs at a time.
    session_pull_requests: tokio::sync::Mutex<session_pull_request_refresh::RefreshMemory>,
}

impl Default for Repositories {
    fn default() -> Repositories {
        Repositories {
            git: git_executor::GitExecutor::new(git_executor::PRODUCTION),
            clones: CloneIndex::default(),
            github: Default::default(),
            session_pull_requests: Default::default(),
        }
    }
}
