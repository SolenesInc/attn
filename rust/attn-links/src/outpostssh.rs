//! Runs attn on another machine through the ssh of this one: one master connection for each machine, and every command,
//! file and bridge inside of it.

mod command;
mod install;
mod master;
mod probe;

pub use install::{Pusher, REMOVE_STEP_TIMEOUT, REMOVE_STEP_TIMER, UNKNOWN_COMMAND_EXIT};
pub use master::{Client, control_path, control_root, exit_instance_masters};
pub use probe::{Probe, kill_user_processes};

use std::fmt::{Display, Formatter};
use std::sync::Arc;

use attn_rt::CtxError;

use crate::bridge::Refusal;

/// What `attn _bridge` exits with while the daemon that it waits for is alive and still starts: sysexits' EX_TEMPFAIL.
pub const STILL_STARTING_EXIT: i32 = 75;

/// How a command on the other machine ended, or ssh itself, which exits with 255.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub exit_code: i32,
    pub stderr: String,
}

impl Display for Failure {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(self.stderr.trim())
    }
}

impl std::error::Error for Failure {}

impl Failure {
    /// Whether a person can mend it by connecting once in a terminal.
    pub fn connectable(&self) -> bool {
        const SAMPLES: [&str; 4] = [
            "permission denied",
            "host key verification failed",
            "remote host identification has changed",
            "too many authentication failures",
        ];
        let said = self.stderr.to_lowercase();
        self.exit_code == 255 && SAMPLES.iter().any(|sample| said.contains(sample))
    }

    /// Whether the machine answered that its daemon is not ready yet.
    pub fn still_starting(&self) -> bool {
        self.exit_code == STILL_STARTING_EXIT
    }
}

#[derive(Clone, Debug)]
pub struct Error {
    text: String,
    kind: Kind,
}

#[derive(Clone, Debug)]
enum Kind {
    Failed(Failure),
    Refused(Arc<Refusal>),
    Ended(CtxError),
    Other,
}

impl Display for Error {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.text)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn failure(&self) -> Option<&Failure> {
        match &self.kind {
            Kind::Failed(failure) => Some(failure),
            _ => None,
        }
    }

    /// Why attn itself does not connect to that address.
    pub fn refusal(&self) -> Option<&Arc<Refusal>> {
        match &self.kind {
            Kind::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }

    pub fn ended(&self) -> Option<&CtxError> {
        match &self.kind {
            Kind::Ended(err) => Some(err),
            _ => None,
        }
    }

    fn within(self, before: &str) -> Error {
        Error {
            text: format!("{before}: {}", self.text),
            ..self
        }
    }
}

impl From<String> for Error {
    fn from(text: String) -> Error {
        Error {
            text,
            kind: Kind::Other,
        }
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        Error {
            text: failure.to_string(),
            kind: Kind::Failed(failure),
        }
    }
}

impl From<Arc<Refusal>> for Error {
    fn from(refusal: Arc<Refusal>) -> Error {
        Error {
            text: refusal.detail.to_string(),
            kind: Kind::Refused(refusal),
        }
    }
}

impl From<CtxError> for Error {
    fn from(err: CtxError) -> Error {
        Error {
            text: err.to_string(),
            kind: Kind::Ended(err),
        }
    }
}
