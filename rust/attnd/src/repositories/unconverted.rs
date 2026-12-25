//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "create_worktree",
        "create_worktree_from_branch",
        "delete_worktree",
        "get_repo_info",
        "kept_conversation_forget",
        "kept_conversation_keep",
        "kept_conversation_list",
        "repositories_read",
        "repository_default_clone",
        "repository_pin",
        "repository_resolve",
        "worktree_discard",
        "worktree_keep",
        "worktree_list",
        "worktree_refresh",
        "worktree_removal_preview",
        "worktree_restore",
        "worktree_sweep_log",
    ],
    socket: &[
        "create_worktree",
        "delete_worktree",
        "kept_conversation_forget",
        "kept_conversation_keep",
        "kept_conversation_list",
        "worktree_discard",
        "worktree_keep",
        "worktree_list",
        "worktree_refresh",
        "worktree_removal_preview",
        "worktree_restore",
        "worktree_sweep_log",
    ],
    machine: &[
        "checkout_inspect",
        "create_worktree",
        "create_worktree_from_branch",
        "delete_worktree",
        "get_repo_info",
        "repository_clone",
        "repository_scan",
        "worktree_removal_prepare",
        "worktree_removed",
        "worktree_seed_owners",
        "worktree_work",
    ],
    steps: &[Step::ClaimLeftoverSaves, Step::SettleLeftoverSaves],
    jobs: &["native_build_cache_prune", "worktree_sweep"],
    parts: &[
        (
            "showing the branch that the folder of a session moves to",
            "a session keeps the branch it had",
        ),
        (
            "removing the native build caches of checkouts that are gone",
            "they stay until the Go daemon runs",
        ),
    ],
    ..Unconverted::NOTHING
};
