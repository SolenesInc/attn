//! Git, worktrees, checkouts and pull requests.

mod awaited;
mod branch;
mod checkout_keys;
mod checkout_machine;
mod commands_pr;
mod git_domain_helpers;
mod git_operation;
mod github_hosts;
mod launch_worktree;
mod machine_pick;
mod native_build_cache;
mod pr_details;
mod prelude;
mod repository_machine;
mod repository_places;
mod repository_resolve;
mod repository_start;
mod session_pull_request_refresh;
mod session_pull_requests;
mod worktree;
mod worktree_machine;
mod worktree_recovery;
mod worktree_registry;
mod worktree_removal_preview;
mod worktree_removed;
mod worktree_saved;
mod worktree_surface;
mod worktree_sweep;
mod worktree_sweep_policy;
mod worktree_sweep_start;
mod worktree_unrecoverable;
mod worktree_work;
mod ws_pr;

use serde_json::{Value, json};

use crate::prelude::*;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    branch::register(f);
    ws_pr::register(f);
    commands_pr::register(f);
    github_hosts::register(f);
    session_pull_requests::register(f);
    session_pull_request_refresh::register(f);
    git_operation::register(f);
    launch_worktree::register(f);
    checkout_machine::register(f);
    worktree::register(f);
    worktree_removed::register(f);
    worktree_machine::register(f);
    worktree_work::register(f);
    worktree_surface::register(f);
    worktree_recovery::register(f);
    worktree_removal_preview::register(f);
    worktree_saved::register(f);
    worktree_sweep::register(f);
    worktree_sweep_start::register(f);
    native_build_cache::register(f);
    repository_machine::register(f);
    repository_places::register(f);
    repository_resolve::register(f);
}

/// The answer to a socket command that has nothing to tell but whether it was done.
fn outcome(done: Result<(), String>) -> Value {
    match done {
        Ok(()) => json!({"ok": true}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::repositories::RepositoriesInterfaceTable =
    attnd_api::provide_repositories!();
