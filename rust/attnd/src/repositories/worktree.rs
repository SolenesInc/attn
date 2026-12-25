use attn_git::Error;
use attn_git::git::WorktreeEntry;
use attn_protocol::Worktree as WireWorktree;
use attn_rt::golang::{rfc3339, rfc3339_local, zero_time};
use attn_store::Worktree;

/// Why a worktree was not deleted, as the app tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteFailure {
    DirtyWorktree,
    Kept,
    ProviderError,
    NotFound,
    GitError,
    InUse,
}

impl DeleteFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            DeleteFailure::DirtyWorktree => "dirty_worktree",
            DeleteFailure::Kept => "kept",
            DeleteFailure::ProviderError => "provider_error",
            DeleteFailure::NotFound => "not_found",
            DeleteFailure::GitError => "git_error",
            DeleteFailure::InUse => "in_use",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeleteError {
    pub err: Error,
    pub kind: DeleteFailure,
}

fn created_at(wt: &Worktree) -> String {
    match wt.created_at {
        Some(at) => rfc3339_local(at),
        None => rfc3339(zero_time()),
    }
}

pub fn stored_worktrees(stored: &[Worktree]) -> Vec<WireWorktree> {
    let shown = stored.iter().map(|wt| WireWorktree {
        path: wt.path.clone(),
        branch: wt.branch.clone(),
        main_repo: wt.main_repo.clone(),
        created_at: Some(created_at(wt)),
        ..WireWorktree::default()
    });
    shown.collect()
}

/// What git lists, with the dates that attn knows.
pub fn listed_worktrees(
    main_repo: &str,
    live: Vec<WorktreeEntry>,
    stored: &[Worktree],
) -> Vec<WireWorktree> {
    let others = live.into_iter().filter(|entry| entry.path != main_repo);
    let shown = others.map(|entry| WireWorktree {
        created_at: stored
            .iter()
            .find(|wt| wt.path == entry.path)
            .map(created_at),
        path: entry.path,
        branch: entry.branch,
        main_repo: main_repo.into(),
        ..WireWorktree::default()
    });
    shown.collect()
}
