use std::time::SystemTime;

use attn_git::Error;
use attn_git::failure::{DeleteFailure, failure_of};
use attn_protocol::{GitOperation, WebSocketEvent};
use attn_rt::golang::rfc3339_local;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::worktree::DeleteError;
use crate::daemon::{Daemon, Features};

pub const GIT_OPERATION_STARTED: &str = "git.operation.started";
pub const GIT_OPERATION_FINISHED: &str = "git.operation.finished";

pub const REFRESH_REPOSITORY: &str = "refresh_repository";
pub const DELETE_WORKTREE: &str = "delete_worktree";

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
        #[expect(
            clippy::disallowed_methods,
            reason = "a running git operation is kept in memory"
        )]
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
