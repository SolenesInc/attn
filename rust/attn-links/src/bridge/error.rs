use std::io;
use std::sync::Arc;

use attn_foundation::DisplayReason;
use attn_harness::chatlog::Failure;
use attn_rt::CtxError;
use attn_rt::golang::text::os_error;
use serde::{Deserialize, Serialize};

use super::hello::Refusal;
use super::transport::RejectReason;

/// What a bridge failed with: Go's words, and what Go's callers look for in the chain of errors behind them.
#[derive(Clone, Debug)]
pub struct Error {
    text: String,
    kind: Kind,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Refused(Arc<Refusal>),
    Rejected(Box<CallRejected>),
    /// The bridge ended before the answer to an input came.
    Unanswered,
    Timeout,
    Canceled,
    ConnectionRefused,
    /// The peer or the connection went away.
    Closed,
    Eof,
    UnexpectedEof,
    Unreachable,
    PeerSpeaksSsh,
    /// What the connection under the bridge failed with, in its owner's own type.
    Connection(Arc<dyn std::error::Error + Send + Sync>),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallErrorCode {
    SessionNotFound,
    Transient,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRejected {
    pub kind: String,
    pub reason: DisplayReason,
    /// None when the call ran and answered with an error.
    pub code: Option<RejectReason>,
    pub error_code: Option<CallErrorCode>,
    /// What a chat failed with, when the call was one to a chat.
    pub failure: Option<Failure>,
}

/// Why a call that ran has no response.
#[derive(Debug)]
pub struct Unanswerable {
    pub reason: String,
    pub error_code: Option<CallErrorCode>,
    pub failure: Option<Failure>,
}

impl From<String> for Unanswerable {
    fn from(reason: String) -> Unanswerable {
        Unanswerable {
            reason,
            error_code: None,
            failure: None,
        }
    }
}

impl CallRejected {
    pub(super) fn decoded(
        kind: impl Into<String>,
        reason: String,
        code: Option<RejectReason>,
        error_code: Option<CallErrorCode>,
        failure: Option<Failure>,
    ) -> CallRejected {
        let error_code = error_code.or_else(|| {
            reason
                .contains("session not found")
                .then_some(CallErrorCode::SessionNotFound)
        });
        CallRejected {
            kind: kind.into(),
            reason: DisplayReason::from(reason),
            code,
            error_code,
            failure,
        }
    }

    pub fn transient(&self) -> bool {
        matches!(
            self.code,
            Some(RejectReason::ConnectionFailed | RejectReason::ResourceShortage)
        ) || matches!(self.error_code, Some(CallErrorCode::Transient))
    }

    pub fn is_session_not_found(&self) -> bool {
        matches!(self.error_code, Some(CallErrorCode::SessionNotFound))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.text)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn new(text: impl Into<String>) -> Error {
        Error::of(Kind::Other, text)
    }

    pub(super) fn of(kind: Kind, text: impl Into<String>) -> Error {
        let text = text.into();
        Error { text, kind }
    }

    pub(super) fn eof() -> Error {
        Error::of(Kind::Eof, "EOF")
    }

    pub fn is_eof(&self) -> bool {
        matches!(self.kind, Kind::Eof)
    }

    pub(super) fn unexpected_eof() -> Error {
        Error::of(Kind::UnexpectedEof, "unexpected EOF")
    }

    pub(super) fn timeout() -> Error {
        Error::of(Kind::Timeout, "i/o timeout")
    }

    pub fn unanswered() -> Error {
        Error::of(Kind::Unanswered, "the bridge ended before the answer")
    }

    pub(super) fn rejected(rejected: CallRejected) -> Error {
        let text = rejected.reason.to_string();
        Error::of(Kind::Rejected(Box::new(rejected)), text)
    }

    /// Go's fmt.Errorf("before: %w", err).
    pub fn within(self, before: &str) -> Error {
        Error {
            text: format!("{before}: {}", self.text),
            kind: self.kind,
        }
    }

    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    /// Whether the bridge failed after a sent command may already have reached the peer.
    pub fn is_uncertain(&self) -> bool {
        matches!(
            self.kind,
            Kind::Closed
                | Kind::Eof
                | Kind::UnexpectedEof
                | Kind::Timeout
                | Kind::Unanswered
                | Kind::Canceled
        )
    }

    pub fn refusal(&self) -> Option<&Arc<Refusal>> {
        match &self.kind {
            Kind::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }

    /// The error of the connection's owner, such as how an ssh ended.
    pub fn connection<T: std::error::Error + 'static>(&self) -> Option<&T> {
        match &self.kind {
            Kind::Connection(err) => err.downcast_ref(),
            _ => None,
        }
    }

    pub fn call_rejected(&self) -> Option<&CallRejected> {
        match &self.kind {
            Kind::Rejected(rejected) => Some(rejected),
            _ => None,
        }
    }

    /// Go's ErrorKind: the same words for each way the same thing goes wrong, so that a retry which fails alike is known.
    pub fn error_kind(&self) -> String {
        match &self.kind {
            Kind::Refused(refusal) => format!("refused {}: {}", refusal.reason, refusal.detail),
            Kind::Timeout => "timeout".into(),
            Kind::ConnectionRefused => "connection refused".into(),
            Kind::Closed | Kind::Eof | Kind::UnexpectedEof | Kind::PeerSpeaksSsh => {
                "connection closed".into()
            }
            Kind::Unreachable => "unreachable".into(),
            Kind::Rejected(_)
            | Kind::Unanswered
            | Kind::Canceled
            | Kind::Connection(_)
            | Kind::Other => self.text.clone(),
        }
    }
}

impl From<Arc<Refusal>> for Error {
    fn from(refusal: Arc<Refusal>) -> Error {
        let text = refusal.detail.to_string();
        Error::of(Kind::Refused(refusal), text)
    }
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Error {
        Arc::new(refusal).into()
    }
}

impl From<CtxError> for Error {
    fn from(err: CtxError) -> Error {
        let kind = match err {
            CtxError::DeadlineExceeded => Kind::Timeout,
            CtxError::Canceled => Kind::Canceled,
            CtxError::Cause(_) => Kind::Other,
        };
        Error::of(kind, err.to_string())
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Error {
        let kind = match err.raw_os_error() {
            Some(libc::ECONNREFUSED) => Kind::ConnectionRefused,
            Some(libc::ECONNRESET | libc::ECONNABORTED | libc::EPIPE) => Kind::Closed,
            Some(libc::EHOSTUNREACH | libc::ENETUNREACH | libc::EHOSTDOWN) => Kind::Unreachable,
            Some(libc::ETIMEDOUT) => Kind::Timeout,
            Some(_) => Kind::Other,
            None => match err.kind() {
                io::ErrorKind::TimedOut => Kind::Timeout,
                io::ErrorKind::UnexpectedEof
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionReset => Kind::Closed,
                _ => Kind::Other,
            },
        };
        let text = os_error(&err);
        match err.into_inner() {
            Some(under) if matches!(kind, Kind::Other) => {
                Error::of(Kind::Connection(under.into()), text)
            }
            _ => Error::of(kind, text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_bridge_errors_cover_closed_timeout_unanswered_and_canceled() {
        let uncertain = [
            Error::unanswered(),
            Error::from(io::Error::new(io::ErrorKind::UnexpectedEof, "EOF")),
            Error::from(CtxError::DeadlineExceeded),
            Error::from(CtxError::Canceled),
        ];
        for err in uncertain {
            assert!(err.is_uncertain(), "{err:?}");
        }
        let offline = Error::from(io::Error::from_raw_os_error(libc::EHOSTUNREACH));
        assert!(!offline.is_uncertain(), "{offline:?}");
    }
}
