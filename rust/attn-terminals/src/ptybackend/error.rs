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
    /// The connection failed, for whatever reason.
    Connection,
    TimedOut,
    Canceled,
}

impl Kind {
    fn says(self) -> &'static str {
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
    pub(super) fn says(kind: Kind, detail: &str) -> Error {
        Error {
            text: format!("{}: {detail}", kind.says()),
            kinds: vec![kind],
        }
    }

    pub(super) fn within(mut self, what: &str) -> Error {
        self.text = format!("{what}: {}", self.text);
        self
    }

    pub(super) fn reworded(mut self, text: String) -> Error {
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

    pub(super) fn has_text(&self, any_of: &[&str]) -> bool {
        let text = self.text.to_lowercase();
        any_of.iter().any(|part| text.contains(part))
    }

    fn from_io(text: String, kind: ErrorKind) -> Error {
        let kinds = match kind {
            ErrorKind::NotFound => vec![Kind::FileMissing],
            ErrorKind::ConnectionRefused => vec![Kind::ConnectionRefused],
            ErrorKind::TimedOut => vec![Kind::TimedOut],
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
            ConnError::Ended => Error::new(text),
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
    let words = [
        "broken pipe",
        "connection reset",
        "closed network connection",
    ];
    err.is(Kind::Connection) || err.has_text(&words)
}

pub(super) fn is_retiring_shared_host(err: &Error) -> bool {
    let kinds = [
        Kind::HostRetired,
        Kind::ConnectionRefused,
        Kind::FileMissing,
    ];
    kinds.iter().any(|kind| err.is(*kind))
        || is_connection_lost(err)
        || err.text.contains("host is shutting down")
}

pub(super) fn is_transient_recovery_error(err: &Error) -> bool {
    err.is(Kind::TimedOut)
        || err.has_text(&[
            "timeout",
            "temporarily unavailable",
            "connection refused",
            "connection reset",
            "broken pipe",
        ])
}
