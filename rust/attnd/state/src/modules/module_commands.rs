use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_modules::modules::Command;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio_util::sync::CancellationToken;

use crate::modules::module_programs::ProgramProcess;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunKey {
    pub profile: String,
    pub run_id: String,
}

/// How a run of a module's command ended.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RunResult {
    pub command: String,
    pub module: String,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<RawValue>>,
    pub run_id: String,
}

/// An error that everyone who waits for a run gets.
#[derive(Clone, Debug)]
pub struct Shared(pub Arc<HandlerError>);

impl std::fmt::Display for Shared {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(to)
    }
}

impl std::error::Error for Shared {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&**self.0)
    }
}

/// A run that the home watches: claimed under its id before anything else happens, so a second caller of the
/// command with the same id waits for the first one's answer instead of running it again.
pub struct CommandRun {
    pub key: RunKey,
    pub command: Command,
    pub state: Mutex<RunState>,
    pub done: CancellationToken,
}

pub struct RunState {
    pub process: Option<Arc<ProgramProcess>>,
    pub ending: bool,
    pub result: RunResult,
    pub err: Option<Shared>,
}
