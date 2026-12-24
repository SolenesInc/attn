use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::golang;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{CommitGuard, Failure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Failed,
    Done,
    Dead,
}

impl State {
    pub fn terminal(self) -> bool {
        matches!(self, State::Done | State::Dead)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Running => "running",
            State::Failed => "failed",
            State::Done => "done",
            State::Dead => "dead",
        }
    }

    pub fn parse(name: &str) -> Option<State> {
        [
            State::Queued,
            State::Running,
            State::Failed,
            State::Done,
            State::Dead,
        ]
        .into_iter()
        .find(|state| state.as_str() == name)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub unique_key: String,
    pub priority: i64,
    /// JSON, or empty.
    pub payload: String,
    /// JSON, or empty.
    pub result: String,
    pub state: State,
    pub attempts: i64,
    /// Zero for the runner's own limit.
    pub max_attempts: i64,
    pub scheduled_at: SystemTime,
    pub last_error: String,
    pub last_diagnostic: String,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
    /// It was enqueued again while it ran, so it runs once more.
    pub requeued: bool,
    /// Of the job that a handler gets. A handler that saves something enters it first.
    pub commit_guard: Arc<CommitGuard>,
}

impl Job {
    /// The default when the job has no payload.
    pub fn decode_payload<T: DeserializeOwned + Default>(&self) -> Result<T, String> {
        if self.payload.is_empty() {
            return Ok(T::default());
        }
        serde_json::from_str(&self.payload).map_err(|err| {
            format!(
                "jobs: decode payload for {} ({}): {err}",
                self.id, self.kind
            )
        })
    }
}

/// A payload or a result as the queue keeps it.
pub fn encode(value: &impl Serialize) -> Result<String, Failure> {
    golang::json(value).map_err(|err| err.to_string().into())
}
