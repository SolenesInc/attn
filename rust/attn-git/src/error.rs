use std::io::ErrorKind;

use attn_rt::CtxError;

/// The text Go gives the error, and what Go's callers find in it with errors.Is and errors.As.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    message: String,
    cause: Cause,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    Other,
    Ended(CtxError),
    Exit(ExitError),
    File(ErrorKind),
    MissingDirectory,
    DiskFull,
    /// Why a checkout is kept as it was.
    Refused(Vec<String>),
    AuthorizationMissing,
    /// Go's exec.ErrNotFound: the program is not on this machine.
    ProgramMissing,
    /// A repository argument that is only a name.
    BareName(String),
    NoToken,
    RateLimited,
    /// GitHub knows no such pull request, or hides it.
    NotOnGitHub,
    /// An answer of GitHub with the status of an error.
    Api(u16),
    /// The daemon stops, so the request was not sent.
    Stopping,
    /// The pull request got another head between two pages of one reading.
    HeadChanged,
    /// The gh on this machine is older than attn needs.
    GhTooOld {
        have: String,
    },
    /// An error that the caller of this crate made and tells apart by this name.
    Named(&'static str),
}

/// Go's exec.ExitError.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitError {
    /// -1 when a signal ended the process.
    pub code: i32,
    pub text: String,
    pub stderr: Vec<u8>,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Error {
        Error::caused(message, Cause::Other)
    }

    pub fn caused(message: impl Into<String>, cause: Cause) -> Error {
        Error {
            message: message.into(),
            cause,
        }
    }

    pub fn ended(err: CtxError) -> Error {
        Error::caused(err.to_string(), Cause::Ended(err))
    }

    pub fn refused(reasons: Vec<String>) -> Error {
        let message = format!("kept as it was: {}", reasons.join("; "));
        Error::caused(message, Cause::Refused(reasons))
    }

    /// Go's %w: other words for the same cause.
    pub fn reworded(self, message: impl Into<String>) -> Error {
        Error::caused(message, self.cause)
    }

    /// Go's "context: %w".
    pub fn within(self, context: &str) -> Error {
        let message = format!("{context}: {}", self.message);
        self.reworded(message)
    }

    pub fn cause(&self) -> &Cause {
        &self.cause
    }

    pub fn is_named(&self, name: &str) -> bool {
        matches!(&self.cause, Cause::Named(named) if *named == name)
    }

    /// Whether the call ended because its context did, with this cause.
    pub fn ended_by(&self, cause: &str) -> bool {
        matches!(&self.cause, Cause::Ended(CtxError::Cause(ended)) if ended == cause)
    }

    pub fn exit(&self) -> Option<&ExitError> {
        match &self.cause {
            Cause::Exit(exit) => Some(exit),
            _ => None,
        }
    }

    pub fn exited_with(&self, code: i32) -> bool {
        self.exit().is_some_and(|exit| exit.code == code)
    }

    pub fn refusal(&self) -> Option<&[String]> {
        match &self.cause {
            Cause::Refused(reasons) => Some(reasons),
            _ => None,
        }
    }

    pub fn not_found(&self) -> bool {
        matches!(
            self.cause,
            Cause::File(ErrorKind::NotFound) | Cause::MissingDirectory
        )
    }

    pub fn is_disk_full(&self) -> bool {
        matches!(
            self.cause,
            Cause::DiskFull | Cause::File(ErrorKind::StorageFull)
        )
    }

    /// The system's ENOTDIR: a part of the path is a file.
    pub fn not_a_folder(&self) -> bool {
        self.cause == Cause::File(ErrorKind::NotADirectory)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// A command that failed, with what it had printed.
#[derive(Debug, Clone)]
pub struct Failed {
    pub output: Vec<u8>,
    pub error: Error,
}

impl From<Failed> for Error {
    fn from(failed: Failed) -> Error {
        failed.error
    }
}
