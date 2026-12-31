use std::io::ErrorKind;

use attn_ptyhost::conn::ConnError;
use attn_rt::CtxError;
use attn_rt::golang::text::PathError;

/// What a caller asks of a failure. One can be several: a host that never got ready because its record is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    SessionNotFound,
    ImageNotFound,
    InputQueueFull,
    HostUnavailable,
    HandoverUnsupported,
    ArtifactRejected,
    HostNotLaunched,
    HostNotReady,
    HostRetired,
    FileMissing,
    ConnectionRefused,
    WouldBlock,
    BrokenConnection,
    /// The connection failed, for whatever reason.
    Connection,
    TimedOut,
    Canceled,
}

impl Kind {
    pub fn says(self) -> &'static str {
        match self {
            Kind::SessionNotFound => "session not found",
            Kind::ImageNotFound => "kitty image not found",
            Kind::InputQueueFull => "input queue full",
            Kind::HostUnavailable => "the shared terminal host is unavailable",
            Kind::HandoverUnsupported => "shared PTY host predates in-place handover",
            Kind::ArtifactRejected => "shared PTY host build is broken",
            Kind::HostNotLaunched => "shared PTY host could not be launched",
            Kind::HostNotReady => "shared PTY host did not become ready",
            Kind::HostRetired => "shared PTY host retired before it was reached",
            Kind::FileMissing => "file does not exist",
            Kind::ConnectionRefused => "connection refused",
            Kind::WouldBlock => "resource temporarily unavailable",
            Kind::BrokenConnection => "broken pipe",
            Kind::Connection => "use of closed network connection",
            Kind::TimedOut => "context deadline exceeded",
            Kind::Canceled => "context canceled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    text: String,
    kinds: Vec<Kind>,
}

impl Error {
    pub fn new(text: impl Into<String>) -> Error {
        Error {
            text: text.into(),
            kinds: Vec::new(),
        }
    }

    pub fn of(kind: Kind) -> Error {
        Error {
            text: kind.says().into(),
            kinds: vec![kind],
        }
    }

    pub fn is(&self, kind: Kind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Go's `fmt.Errorf("%w: ...", kind)`.
    pub fn says(kind: Kind, detail: &str) -> Error {
        Error {
            text: format!("{}: {detail}", kind.says()),
            kinds: vec![kind],
        }
    }

    pub(super) fn within(mut self, what: &str) -> Error {
        self.text = format!("{what}: {}", self.text);
        self
    }

    pub fn reworded(mut self, text: String) -> Error {
        self.text = text;
        self
    }

    pub(super) fn and_so(self, kind: Kind) -> Error {
        let mut err = self.within(kind.says());
        err.kinds.push(kind);
        err
    }

    /// The terminal is unknown, or its host has gone with its files.
    pub fn gone(&self) -> bool {
        self.is(Kind::SessionNotFound) || self.is(Kind::FileMissing)
    }

    pub fn is_attach_retryable(&self) -> bool {
        if self.is(Kind::SessionNotFound) || self.is(Kind::Canceled) {
            return false;
        }
        [
            Kind::FileMissing,
            Kind::ConnectionRefused,
            Kind::WouldBlock,
            Kind::BrokenConnection,
            Kind::TimedOut,
            Kind::HostRetired,
        ]
        .iter()
        .any(|kind| self.is(*kind))
    }

    fn from_io(text: String, kind: ErrorKind) -> Error {
        let kinds = match kind {
            ErrorKind::NotFound => vec![Kind::FileMissing],
            ErrorKind::ConnectionRefused => vec![Kind::ConnectionRefused],
            ErrorKind::TimedOut => vec![Kind::TimedOut],
            ErrorKind::WouldBlock => vec![Kind::WouldBlock],
            ErrorKind::BrokenPipe
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::UnexpectedEof => vec![Kind::BrokenConnection],
            _ => Vec::new(),
        };
        Error { text, kinds }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.text)
    }
}

impl std::error::Error for Error {}

impl From<CtxError> for Error {
    fn from(err: CtxError) -> Error {
        let kind = match err {
            CtxError::DeadlineExceeded => Kind::TimedOut,
            _ => Kind::Canceled,
        };
        Error {
            text: err.to_string(),
            kinds: vec![kind],
        }
    }
}

impl From<PathError> for Error {
    fn from(err: PathError) -> Error {
        Error::from_io(err.to_string(), err.err.kind())
    }
}

impl From<attn_ptyhost::ReadError> for Error {
    fn from(err: attn_ptyhost::ReadError) -> Error {
        match err {
            attn_ptyhost::ReadError::File(why) => why.into(),
            attn_ptyhost::ReadError::Json(why) => Error::new(why),
        }
    }
}

impl From<ConnError> for Error {
    fn from(err: ConnError) -> Error {
        let text = err.to_string();
        let mut failed = match err {
            ConnError::Unreadable(_) => return Error::new(text),
            ConnError::Ended => Error::of(Kind::BrokenConnection).reworded(text),
            ConnError::Dial(kind, _) | ConnError::Send(kind, _) | ConnError::Receive(kind, _) => {
                Error::from_io(text, kind)
            }
        };
        failed.kinds.push(Kind::Connection);
        failed
    }
}

/// Whether the connection failed and another one may do.
pub(super) fn is_connection_lost(err: &Error) -> bool {
    err.is(Kind::Connection) || err.is(Kind::BrokenConnection)
}

pub(super) fn is_retiring_shared_host(err: &Error) -> bool {
    let kinds = [
        Kind::HostRetired,
        Kind::ConnectionRefused,
        Kind::FileMissing,
    ];
    kinds.iter().any(|kind| err.is(*kind)) || is_connection_lost(err)
}

pub(super) fn is_transient_recovery_error(err: &Error) -> bool {
    [
        Kind::TimedOut,
        Kind::WouldBlock,
        Kind::ConnectionRefused,
        Kind::BrokenConnection,
    ]
    .iter()
    .any(|kind| err.is(*kind))
}

#[cfg(test)]
mod tests {
    use attn_ptyhost::ptyworker::{ERR_SHUTTING_DOWN, RpcError};

    use super::*;
    use crate::ptybackend::link::rpc_error;

    #[test]
    fn classification_survives_rewritten_english_text() {
        let broken = Error::from(ConnError::Send(
            ErrorKind::BrokenPipe,
            "opaque transport fault".into(),
        ));
        assert!(is_connection_lost(&broken));
        assert!(is_retiring_shared_host(&broken));
        assert!(is_transient_recovery_error(&broken));
        assert!(broken.is_attach_retryable());

        let ended = Error::from(ConnError::Ended);
        assert!(is_connection_lost(&ended));
        assert!(is_retiring_shared_host(&ended));
        assert!(is_transient_recovery_error(&ended));
        assert!(ended.is_attach_retryable());
        assert_eq!(ended.to_string(), "EOF");

        let would_block = Error::from(ConnError::Receive(
            ErrorKind::WouldBlock,
            "busy right now".into(),
        ));
        assert!(is_transient_recovery_error(&would_block));
        assert!(would_block.is_attach_retryable());

        let shutting_down = rpc_error(
            "s1",
            Some(RpcError {
                code: ERR_SHUTTING_DOWN.into(),
                message: "completely reworded exit notice".into(),
            }),
        );
        assert!(is_retiring_shared_host(&shutting_down));
        assert!(shutting_down.is_attach_retryable());
        assert_eq!(shutting_down.to_string(), "completely reworded exit notice");

        let legacy_shutting_down = rpc_error(
            "s1",
            Some(RpcError {
                code: attn_ptyhost::ptyworker::ERR_IO.into(),
                message: "host is shutting down".into(),
            }),
        );
        assert!(is_retiring_shared_host(&legacy_shutting_down));
        assert!(legacy_shutting_down.is_attach_retryable());
        assert_eq!(legacy_shutting_down.to_string(), "host is shutting down");

        let other_io = rpc_error(
            "s1",
            Some(RpcError {
                code: attn_ptyhost::ptyworker::ERR_IO.into(),
                message: "permission denied".into(),
            }),
        );
        assert!(!is_retiring_shared_host(&other_io));
        assert!(!other_io.is_attach_retryable());

        let prose_only = Error::new(
            "host is shutting down: broken pipe: connection reset: connection refused: timeout",
        );
        assert!(!is_connection_lost(&prose_only));
        assert!(!is_retiring_shared_host(&prose_only));
        assert!(!is_transient_recovery_error(&prose_only));
        assert!(!prose_only.is_attach_retryable());
    }
}
