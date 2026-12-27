//! Runs git.

mod branch;
mod changed_files;
mod changes;
mod checkout_save;
mod clone;
mod command;
#[cfg(test)]
mod corpus;
mod identity;
mod landed;
mod materialize;
mod rebuildable;
mod replaceable;
mod repository;
mod resolve;
mod restore;
mod saved_loss;
mod scan;
mod search;
mod sign_in;
mod snapshot;
mod sweep;
mod traits;
mod worktree;

pub use branch::expand_path;
pub use changed_files::{ChangedFile, ChangedWork};
pub use changes::WorktreeChanges;
pub use checkout_save::{DELEGATION_OWNER_FILE, SavedCheckout};
pub use command::{Client, Operation, REPOSITORY_ENV, set_log_func};
pub use identity::{Identity, OwnerName, RepoArg, parse_identity, parse_remote, parse_repo_arg};
pub use materialize::repository_cache_key;
pub use rebuildable::{REBUILDABLE_FILE, Rebuildable};
pub use replaceable::{IgnoredEntries, Vouched, file_sum, same_bytes, sort_ignored};
pub use repository::{BranchInfo, canonicalize_path};
pub use restore::{Preview, Restored};
pub use saved_loss::{LostCommit, SavedLoss};
pub use scan::{Checkout, CloneIndex, ScanRoot, read_origin_url};
pub use search::{GrepHit, GrepResult};
pub use sign_in::{forge_sign_in, last_line};
pub use snapshot::{Blob, FileChange, LeftOut, UNTRACKED_LIMITS, UntrackedLimits};
pub use sweep::{Unsaved, WorktreeSetup, WorktreeState, newest_tree_mod_time};
pub use traits::{RepoTraits, read_repo_traits};
pub use worktree::{
    WorktreeEntry, generate_worktree_path, main_repo_from_worktree, repository_top,
    repository_worktrees,
};
