use std::io;

use attn_foundation::command::{CommandError, HandlerError, Refusal};
use attn_foundation::protocol::RefusedError;
use attn_protocol::go_values::{REFUSAL_NOT_FOUND, REFUSAL_UNCLASSIFIED};
use attn_rt::docstore::DocError;
use attn_store::StoreError;

/// Why the garden did not do what it was asked.
#[derive(Debug)]
pub enum Error {
    Refused(RefusedError),
    /// A seed changed after the revision that somebody decided on.
    RevisionMoved(RefusedError),
    /// A seed belongs to another profile than the one that asked for it.
    Elsewhere {
        seed: String,
        refused: RefusedError,
    },
    /// A seed's body changed after somebody read it to edit it.
    BodyMoved(String),
    Documents(DocError),
    /// A command refused with a code of its own, and what the refusal says to somebody who did not run a command.
    Command {
        refusal: Refusal,
        text: String,
    },
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn is_undeclared(&self) -> bool {
        matches!(self, Error::Documents(DocError::Undeclared { .. }))
    }

    /// What somebody hears who may not know that another profile has the seed.
    pub fn hiding_other_profiles(self) -> Error {
        match self {
            Error::Elsewhere { seed, .. } => no_such_seed(&seed),
            err => err,
        }
    }
}

pub fn no_such_seed(id: &str) -> Error {
    let text = format!("no seed {id} is planted here; `{{attn seed ls}}` lists the garden");
    RefusedError::new(REFUSAL_NOT_FOUND, text).into()
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Refused(err)
            | Error::RevisionMoved(err)
            | Error::Elsewhere { refused: err, .. } => err.fmt(f),
            Error::Documents(err) => err.fmt(f),
            Error::BodyMoved(err) | Error::Other(err) | Error::Command { text: err, .. } => {
                f.write_str(err)
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Refused(err)
            | Error::RevisionMoved(err)
            | Error::Elsewhere { refused: err, .. } => Some(err),
            Error::Command { refusal, .. } => Some(refusal),
            Error::Documents(_) | Error::BodyMoved(_) | Error::Other(_) => None,
        }
    }
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Error {
        Error::Command {
            text: refusal.to_string(),
            refusal,
        }
    }
}

impl From<RefusedError> for Error {
    fn from(err: RefusedError) -> Error {
        Error::Refused(err)
    }
}

impl From<DocError> for Error {
    fn from(err: DocError) -> Error {
        Error::Documents(err)
    }
}

impl From<StoreError> for Error {
    fn from(err: StoreError) -> Error {
        Error::Other(err.to_string())
    }
}

impl From<Error> for CommandError {
    fn from(err: Error) -> CommandError {
        match err {
            Error::Refused(err)
            | Error::RevisionMoved(err)
            | Error::Elsewhere { refused: err, .. } => err.into(),
            Error::Command { refusal, .. } => refusal.into(),
            Error::Documents(err) => CommandError::internal("", err),
            Error::BodyMoved(err) | Error::Other(err) => {
                CommandError::internal("", io::Error::other(err))
            }
        }
    }
}

impl From<CommandError> for Error {
    fn from(err: CommandError) -> Error {
        match err {
            CommandError::Refusal(refusal) => Error::Command {
                text: refusal.to_string(),
                refusal,
            },
            CommandError::Retryable { .. } => {
                let refusal = err.to_refusal();
                Error::Command {
                    text: refusal.to_string(),
                    refusal,
                }
            }
            CommandError::Internal { .. } => {
                let refusal = err.to_refusal();
                if refusal.code == REFUSAL_UNCLASSIFIED {
                    Error::Other(refusal.message)
                } else {
                    Error::Command {
                        text: refusal.to_string(),
                        refusal,
                    }
                }
            }
        }
    }
}

impl From<HandlerError> for Error {
    fn from(err: HandlerError) -> Error {
        let err = match err.downcast::<Error>() {
            Ok(err) => return *err,
            Err(err) => err,
        };
        let err = match err.downcast::<RefusedError>() {
            Ok(refused) => return Error::Refused(*refused),
            Err(err) => err,
        };
        match err.downcast::<Refusal>() {
            Ok(refusal) => (*refusal).into(),
            Err(err) => Error::Other(err.to_string()),
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Error {
        Error::Other(err.to_string())
    }
}

impl From<String> for Error {
    fn from(err: String) -> Error {
        Error::Other(err)
    }
}

pub fn refuse<T>(reason: &'static str, text: impl Into<String>) -> Result<T> {
    Err(RefusedError::new(reason, text).into())
}
