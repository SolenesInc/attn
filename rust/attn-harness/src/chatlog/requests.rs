use attn_protocol::{ChatRequest, ChatRequestStatus};
use attn_rt::gojson::is_default;
use attnx_kernel::{
    ContinueProgress, EntryId, Settlement, SubmissionProgress, SubmissionRecord, Unanswered,
};
use serde::{Deserialize, Serialize};

use super::{Failure, FailureKind};
use crate::Error;

/// How many settled client requests stay in `ChatState.requests` and `RequestDoc` beside all pending ones.
/// Receipt (2026-12-30): a client looks in `ChatState.requests` only for commands it had in flight across
/// a disconnect or restart; 32 covers any in-flight burst while keeping fresh watches small, and kernel
/// `submissions` keep every request permanently so an older id is still found by sending it again.
pub const SETTLED_REQUEST_WINDOW: usize = 32;

/// Sentinel `EntryId` used when a request settles `Done` in a commit that appends no kernel `Entry`.
/// Verified against pinned `attnx-kernel` (`cafde11`): nothing in the kernel reads or follows
/// `ContinueProgress::Done { answer }` across forks, go-back, or recovery. Tracked on `s-byh9zr`.
pub(super) const NO_ENTRY: EntryId = EntryId(0);

/// The kind of client command stored in a chat's log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestCommand {
    Send,
    Stop,
    Compact,
    Approve,
    DismissFailure,
    PermissionMode,
    Continue,
    Model,
}

impl RequestCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            RequestCommand::Send => "send",
            RequestCommand::Stop => "stop",
            RequestCommand::Compact => "compact",
            RequestCommand::Approve => "approve",
            RequestCommand::DismissFailure => "dismiss_failure",
            RequestCommand::PermissionMode => "permission_mode",
            RequestCommand::Continue => "continue",
            RequestCommand::Model => "model",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    #[default]
    Pending,
    Done,
    Refused,
    Failed,
}

impl RequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RequestStatus::Pending => "pending",
            RequestStatus::Done => "done",
            RequestStatus::Refused => "refused",
            RequestStatus::Failed => "failed",
        }
    }

    pub fn is_settled(self) -> bool {
        !matches!(self, RequestStatus::Pending)
    }
}

/// A client command admitted to a chat's log, with its id and outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRequest {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    pub status: RequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub seq: i64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub submission_id: u64,
}

impl StoredRequest {
    pub fn wire(&self) -> ChatRequest {
        ChatRequest {
            id: self.id.clone(),
            command: self.command.clone(),
            status: ChatRequestStatus::from(self.status.as_str()),
            failure: self.failure.as_ref().map(Failure::wire),
        }
    }

    pub fn into_result(&self) -> Result<(), Error> {
        match self.status {
            RequestStatus::Pending | RequestStatus::Done => Ok(()),
            RequestStatus::Refused | RequestStatus::Failed => Err(self.error()),
        }
    }

    pub fn error(&self) -> Error {
        match &self.failure {
            Some(failure) => failure.clone().into(),
            None => {
                Failure::new(FailureKind::Unknown, format!("request {} failed", self.id)).into()
            }
        }
    }

    pub(super) fn from_submission(record: &SubmissionRecord) -> Option<StoredRequest> {
        let id = record.request_id.clone()?;
        let (status, failure) = match &record.progress {
            SubmissionProgress::Continue(ContinueProgress::Placed) => {
                (RequestStatus::Pending, None)
            }
            SubmissionProgress::Continue(ContinueProgress::Done { .. }) => {
                (RequestStatus::Done, None)
            }
            SubmissionProgress::Continue(ContinueProgress::Unanswered(unanswered)) => {
                let status = match unanswered.reason.as_str() {
                    "refused" => RequestStatus::Refused,
                    _ => RequestStatus::Failed,
                };
                let failure = unanswered
                    .detail
                    .as_ref()
                    .and_then(|value| serde_json::from_value::<Failure>(value.clone()).ok());
                (status, failure)
            }
            _ => return None,
        };
        Some(StoredRequest {
            id,
            command: String::new(),
            status,
            failure,
            seq: 0,
            submission_id: record.id.0,
        })
    }

    pub(super) fn initial_progress(&self, entry: EntryId) -> SubmissionProgress {
        match self.status {
            RequestStatus::Pending => SubmissionProgress::Continue(ContinueProgress::Placed),
            RequestStatus::Done => {
                SubmissionProgress::Continue(ContinueProgress::Done { answer: entry })
            }
            RequestStatus::Refused | RequestStatus::Failed => SubmissionProgress::Continue(
                ContinueProgress::Unanswered(unanswered(self.status, self.failure.as_ref())),
            ),
        }
    }

    pub(super) fn settlement(&self, entry: EntryId) -> Settlement {
        match self.status {
            RequestStatus::Done => Settlement::Answered(entry),
            RequestStatus::Refused | RequestStatus::Failed | RequestStatus::Pending => {
                Settlement::Unanswered(unanswered(self.status, self.failure.as_ref()))
            }
        }
    }
}

fn unanswered(status: RequestStatus, failure: Option<&Failure>) -> Unanswered {
    let reason = match status {
        RequestStatus::Refused => "refused",
        _ => "failed",
    };
    Unanswered {
        reason: reason.into(),
        detail: failure.and_then(|failure| serde_json::to_value(failure).ok()),
    }
}

/// Request admission attached to a chat log commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmitRequest {
    pub id: String,
    pub command: RequestCommand,
    pub status: RequestStatus,
    pub failure: Option<Failure>,
}

impl AdmitRequest {
    pub fn done(id: impl Into<String>, command: RequestCommand) -> Self {
        Self {
            id: id.into(),
            command,
            status: RequestStatus::Done,
            failure: None,
        }
    }

    pub fn pending(id: impl Into<String>, command: RequestCommand) -> Self {
        Self {
            id: id.into(),
            command,
            status: RequestStatus::Pending,
            failure: None,
        }
    }

    pub fn refused(id: impl Into<String>, command: RequestCommand, failure: Failure) -> Self {
        Self {
            id: id.into(),
            command,
            status: RequestStatus::Refused,
            failure: Some(failure),
        }
    }

    pub fn failed(id: impl Into<String>, command: RequestCommand, failure: Failure) -> Self {
        Self {
            id: id.into(),
            command,
            status: RequestStatus::Failed,
            failure: Some(failure),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    Committed(StoredRequest),
    Existing(StoredRequest),
}

impl RequestOutcome {
    pub fn request(&self) -> &StoredRequest {
        match self {
            RequestOutcome::Committed(req) | RequestOutcome::Existing(req) => req,
        }
    }

    pub fn is_existing(&self) -> bool {
        matches!(self, RequestOutcome::Existing(_))
    }
}
