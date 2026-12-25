//! Git, worktrees, checkouts and pull requests.

mod awaited;
pub mod branch;
pub mod checkout_coordinator;
pub mod checkout_machine;
pub mod commands_pr;
pub mod git_domain_helpers;
pub mod git_executor;
pub mod git_operation;
pub mod github_hosts;
pub mod github_polling;
pub mod launch_worktree;
pub mod machine_pick;
pub mod native_build_cache;
pub mod pr_details;
pub mod repository_machine;
pub mod repository_places;
pub mod repository_resolve;
pub mod session_pull_request_refresh;
pub mod session_pull_requests;
mod unconverted;
pub mod worktree;
pub mod worktree_machine;
pub mod worktree_maintenance;
pub mod worktree_recovery;
pub mod worktree_registry;
pub mod worktree_removal_policy;
pub mod worktree_removal_preview;
pub mod worktree_saved;
pub mod worktree_surface;
pub mod worktree_sweep;
pub mod worktree_sweep_policy;
pub mod worktree_unrecoverable;
pub mod worktree_work;
pub mod ws_pr;

use std::sync::Arc;

use attn_git::Error;
use attn_git::git::CloneIndex;
use attn_links::bridge;
use attn_rt::receive::PartError;

use serde_json::{Value, json};

use crate::daemon::Features;
use crate::machines::awaited::git_error_of;

pub fn register(f: &mut Features) {
    branch::register(f);
    ws_pr::register(f);
    commands_pr::register(f);
    github_hosts::register(f);
    session_pull_requests::register(f);
    session_pull_request_refresh::register(f);
    git_operation::register(f);
    checkout_machine::register(f);
    worktree::register(f);
    worktree_machine::register(f);
    worktree_work::register(f);
    worktree_surface::register(f);
    worktree_recovery::register(f);
    worktree_removal_preview::register(f);
    worktree_saved::register(f);
    worktree_sweep::register(f);
    native_build_cache::register(f);
    repository_machine::register(f);
    repository_places::register(f);
    repository_resolve::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}

/// The answer to a socket command that has nothing to tell but whether it was done.
fn outcome(done: Result<(), String>) -> Value {
    match done {
        Ok(()) => json!({"ok": true}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

/// The error of a machine's part, which keeps its cause when this machine ran it, and that another machine refused.
pub fn error_of(err: PartError) -> Error {
    match err.downcast::<Error>() {
        Ok(err) => *err,
        Err(err) => match err.downcast::<bridge::Error>() {
            Ok(err) => git_error_of(&err),
            Err(err) => Error::new(err.to_string()),
        },
    }
}

/// What this feature keeps while the daemon runs.
pub struct Repositories {
    pub git: git_executor::GitExecutor,
    /// The checkouts of this machine, as the last scan found them.
    pub clones: CloneIndex,
    pub scans: repository_resolve::RepositoryScans,
    pub session_directories: worktree_surface::SessionDirectories,
    pub worktree_creators: worktree_surface::WorktreeCreators,
    pub maintenance: Arc<worktree_maintenance::WorktreeMaintenance>,
    pub checkouts: Arc<checkout_coordinator::CheckoutCoordinator>,
    /// What the last daemon left halfway, from its claim at the start until recovery settles it.
    leftover_saves: parking_lot::Mutex<Vec<attn_store::SavedCheckout>>,
    pub github: github_hosts::GitHub,
    /// Held through a refresh of the sessions' pull requests, so that one runs at a time.
    session_pull_requests: session_pull_request_refresh::RefreshMemory,
}

impl Default for Repositories {
    fn default() -> Repositories {
        Repositories {
            git: git_executor::GitExecutor::new(git_executor::PRODUCTION),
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
