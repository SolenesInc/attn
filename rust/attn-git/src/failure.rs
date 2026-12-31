//! The names that the app tells failures of git apart by.

use attn_rt::CtxError;

use crate::git_executor::{CLOSED, QUEUE_SATURATED};
use crate::worktree_maintenance::CLEANUP_PREEMPTED;
use crate::{Cause, Error};

pub const INTEGRATION_REF_UNRESOLVED: &str = "resolve integration ref";

pub const STASHES_UNREADABLE: &str = "worktree stash counts unavailable";

/// What the app says about a failure, and the code that git exited with when only that is known.
#[derive(Debug, PartialEq, Eq)]
pub struct GitFailure {
    pub kind: &'static str,
    pub exit_code: Option<i64>,
}

/// An error of git with one of the names above keeps the cause that Go looks at before the name.
pub fn named(err: Error, name: &'static str) -> Error {
    match err.cause() {
        Cause::Ended(_) | Cause::Named(_) | Cause::ProgramMissing => err,
        _ if missing_directory(&err) => err,
        _ => Error::caused(err.to_string(), Cause::Named(name)),
    }
}

/// Git was to run in a folder that is not there.
fn missing_directory(err: &Error) -> bool {
    matches!(err.cause(), Cause::MissingDirectory)
}

pub fn failure_of(err: &Error, delete: Option<DeleteFailure>) -> GitFailure {
    let kind = match (err.cause(), delete) {
        (Cause::Ended(CtxError::DeadlineExceeded), _) => "timeout",
        (Cause::Ended(CtxError::Canceled), _) => "cancelled",
        _ if err.ended_by(CLEANUP_PREEMPTED) || err.ended_by(CLOSED) => "cancelled",
        (Cause::Named(name), _) if *name == QUEUE_SATURATED => "queue_full",
        _ if missing_directory(err) => "missing_directory",
        (Cause::ProgramMissing, _) => "git_unavailable",
        (Cause::Named(name), _) if *name == INTEGRATION_REF_UNRESOLVED => {
            "integration_ref_unresolved"
        }
        (Cause::Named(name), _) if *name == STASHES_UNREADABLE => "stash_unreadable",
        (_, Some(DeleteFailure::DirtyWorktree)) => "dirty_worktree",
        (_, Some(DeleteFailure::NotFound)) => "worktree_not_found",
        (_, Some(DeleteFailure::ProviderError)) => "provider_error",
        (Cause::Exit(exit), _) => {
            return GitFailure {
                kind: "exited",
                exit_code: Some(exit.code.into()),
            };
        }
        _ => "unclassified",
    };
    GitFailure {
        kind,
        exit_code: None,
    }
}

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

#[cfg(test)]
mod tests {
    use crate::ExitError;

    use super::*;

    #[test]
    fn a_name_never_hides_what_is_said_first() {
        let exit = || {
            let exit = ExitError {
                code: 128,
                text: "exit status 128".into(),
                stderr: Vec::new(),
            };
            Error::caused("git: exit status 128", Cause::Exit(exit))
        };
        let kind = |err: Error| failure_of(&err, None).kind;
        assert_eq!(kind(named(exit(), STASHES_UNREADABLE)), "stash_unreadable");
        let ended = |why| Error::ended(why);
        assert_eq!(
            kind(named(ended(CtxError::Canceled), STASHES_UNREADABLE)),
            "cancelled"
        );
        assert_eq!(
            kind(ended(CtxError::Cause(CLEANUP_PREEMPTED.into()))),
            "cancelled"
        );
        assert_eq!(kind(ended(CtxError::DeadlineExceeded)), "timeout");
        let want = GitFailure {
            kind: "exited",
            exit_code: Some(128),
        };
        assert_eq!(failure_of(&exit(), Some(DeleteFailure::GitError)), want);
        assert_eq!(
            failure_of(&exit(), Some(DeleteFailure::DirtyWorktree)).kind,
            "dirty_worktree"
        );
        assert_eq!(kind(Error::new("something")), "unclassified");
        let missing = Error::caused("rewritten error text", Cause::MissingDirectory);
        assert_eq!(kind(missing), "missing_directory");
        let non_chdir_not_found = Error::caused(
            "chdir /gone: not found",
            Cause::File(std::io::ErrorKind::NotFound),
        );
        assert_eq!(kind(non_chdir_not_found), "unclassified");
    }
}
