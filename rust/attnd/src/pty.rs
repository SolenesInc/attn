use attn_rt::CtxError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    SessionNotFound(String),
    InputQueueFull(String),
    HostRetired,
    HostNotLaunched(String),
    HostNotReady(String),
    ArtifactRejected(String),
    SharedHostUnavailable(String),
    Ctx(CtxError),
    Io(std::io::ErrorKind, String),
    Rpc(String),
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::SessionNotFound(id) => write!(f, "session not found: {id}"),
            Error::InputQueueFull(detail) => write!(f, "input queue full: {detail}"),
            Error::HostRetired => f.write_str("shared PTY host retired before it was reached"),
            Error::HostNotLaunched(why) => {
                write!(f, "shared PTY host could not be launched: {why}")
            }
            Error::HostNotReady(why) => write!(f, "shared PTY host did not become ready: {why}"),
            Error::ArtifactRejected(why) => write!(f, "shared PTY host build is broken: {why}"),
            Error::SharedHostUnavailable(why) => {
                write!(f, "the shared terminal host is unavailable: {why}")
            }
            Error::Ctx(err) => err.fmt(f),
            Error::Io(_, text) | Error::Rpc(text) | Error::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Error {
        Error::Io(err.kind(), err.to_string())
    }
}

impl From<CtxError> for Error {
    fn from(err: CtxError) -> Error {
        Error::Ctx(err)
    }
}

impl Error {
    pub fn other(text: impl Into<String>) -> Error {
        Error::Other(text.into())
    }

    pub fn session_not_found(&self) -> bool {
        matches!(self, Error::SessionNotFound(_))
    }

    /// The runtime is already gone: Go checks ErrSessionNotFound or os.ErrNotExist at each of these places.
    pub fn gone(&self) -> bool {
        self.session_not_found() || matches!(self, Error::Io(std::io::ErrorKind::NotFound, _))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Observation {
    pub source: String,
    pub claim: String,
    pub at: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, Default)]
pub struct ExitInfo {
    pub id: String,
    pub exit_code: i64,
    pub signal: String,
    pub lifecycle_id: String,
}

pub const RUNTIME_LOST_SIGNAL: &str = "worker_unreachable";
