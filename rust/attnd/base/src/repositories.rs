pub mod checkout_machine;
pub mod git_operation;
pub mod github_hosts;
pub mod github_polling;
pub mod launch_worktree;
pub mod machine_pick;
pub mod repository_places;
pub mod repository_resolve;
pub mod session_pull_request_refresh;
pub mod session_pull_requests;
pub mod worktree;
pub mod worktree_recovery;
pub mod worktree_removed;
pub mod worktree_saved;
pub mod worktree_surface;
pub mod worktree_unrecoverable;
pub mod ws_pr;

use attn_git::Error;
use attn_links::bridge;
use attn_rt::receive::PartError;

use crate::machines::awaited::git_error_of;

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
