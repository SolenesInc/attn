use std::time::SystemTime;

use attn_git::{Cause, Error};
use attn_protocol::{GitOperation, WebSocketEvent};
use attn_rt::CtxError;
use attn_rt::golang::rfc3339_local;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::git_executor::{CLOSED, QUEUE_SATURATED};
use super::worktree::{DeleteError, DeleteFailure};
use super::worktree_maintenance::CLEANUP_PREEMPTED;
use crate::daemon::{Daemon, Features};

pub const GIT_OPERATION_STARTED: &str = "git.operation.started";
pub const GIT_OPERATION_FINISHED: &str = "git.operation.finished";

pub const REFRESH_REPOSITORY: &str = "refresh_repository";
pub const DELETE_WORKTREE: &str = "delete_worktree";

/// Go's errIntegrationRefUnresolved, by name.
pub const INTEGRATION_REF_UNRESOLVED: &str = "resolve integration ref";
/// Go's errWorktreeStashCounts, by name.
pub const STASHES_UNREADABLE: &str = "worktree stash counts unavailable";

pub fn register(f: &mut Features) {
    let facts = [GIT_OPERATION_STARTED, GIT_OPERATION_FINISHED];
    f.projections.on(facts, |d, event| async move {
        let envelope: GitOperationPayload = event.decode().unwrap_or_default();
        let operation = match envelope.operation {
            Some(operation) => Some(operation),
            None => d.decode_fact(&event),
        };
        let Some(operation) = operation else { return };
        let path = operation.path.as_deref().unwrap_or_default();
        let profiles = match operation.kind.as_str() {
            _ if !envelope.profiles.is_empty() => envelope.profiles,
            REFRESH_REPOSITORY => d.repo_owner_profiles(path).await,
            _ => d.worktree_owner_profiles(path, "").await,
        };
        let shown = match event.name == GIT_OPERATION_FINISHED {
            true => "git_operation_finished",
            false => "git_operation_started",
        };
        let message = WebSocketEvent {
            event: shown.into(),
            operation: Some(operation),
            ..WebSocketEvent::default()
        };
        d.project_worktree_message(profiles, &message).await;
    });
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitOperationPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitOperation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
}

/// A git operation that the app shows while it runs. End it with `finish` on every path.
#[must_use = "the app shows the operation until it is finished"]
pub struct RunningGitOperation {
    operation: GitOperation,
    profiles: Vec<String>,
    started_at: SystemTime,
}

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
    err.not_found() && err.to_string().contains("chdir ")
}

pub fn failure_of(err: &Error, delete: Option<DeleteFailure>) -> GitFailure {
    let kind = match (err.cause(), delete) {
        (Cause::Ended(CtxError::DeadlineExceeded), _) => "timeout",
        (Cause::Ended(CtxError::Canceled), _) => "cancelled",
        (Cause::Ended(CtxError::Cause(why)), _)
            if [CLEANUP_PREEMPTED, CLOSED].contains(&&why[..]) =>
        {
            "cancelled"
        }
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

impl Daemon {
    pub async fn begin_git_operation(
        &self,
        kind: &str,
        path: &str,
        profiles: Vec<String>,
    ) -> RunningGitOperation {
        let started_at = self.clock.wall();
        let running = RunningGitOperation {
            operation: GitOperation {
                id: Uuid::new_v4().to_string(),
                kind: kind.into(),
                status: "running".into(),
                path: Some(path.into()),
                started_at: rfc3339_local(started_at),
                ..GitOperation::default()
            },
            profiles,
            started_at,
        };
        running.publish(self, GIT_OPERATION_STARTED).await;
        running
    }
}

impl RunningGitOperation {
    async fn publish(&self, d: &Daemon, fact: &str) {
        let payload = GitOperationPayload {
            operation: Some(self.operation.clone()),
            profiles: self.profiles.clone(),
        };
        d.publish_fact_with(fact, &self.operation.id, &payload)
            .await;
    }

    pub async fn finish(self, d: &Daemon, failed: Option<&Error>) {
        self.end(d, failed.map(|err| (err, None))).await;
    }

    pub async fn finish_delete(self, d: &Daemon, failed: Option<&DeleteError>) {
        self.end(d, failed.map(|failed| (&failed.err, Some(failed.kind))))
            .await;
    }

    async fn end(mut self, d: &Daemon, failed: Option<(&Error, Option<DeleteFailure>)>) {
        let finished_at = d.clock.wall();
        self.operation.status = "succeeded".into();
        if let Some((err, delete)) = failed {
            let failure = failure_of(err, delete);
            self.operation.status = "failed".into();
            self.operation.error = Some(err.to_string());
            self.operation.failure = Some(failure.kind.into());
            self.operation.exit_code = failure.exit_code;
        }
        self.operation.finished_at = Some(rfc3339_local(finished_at));
        let took = finished_at.duration_since(self.started_at);
        self.operation.duration_ms = Some(took.unwrap_or_default().as_millis() as i64);
        self.publish(d, GIT_OPERATION_FINISHED).await;
    }
}

#[cfg(test)]
mod tests {
    use attn_git::ExitError;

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
    }
}
