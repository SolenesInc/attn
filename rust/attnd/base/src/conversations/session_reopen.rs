pub mod runtime;

use std::fmt;

use attn_git::Error;
use attn_protocol::ReopenTarget;

/// The worktree that a session needs back, and the outpost that it is on, or "".
#[derive(Debug, Clone)]
pub struct WorktreeReturn {
    pub host: String,
    pub target: ReopenTarget,
}

impl fmt::Display for WorktreeReturn {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (session, cwd) = (&self.target.session_id, &self.target.cwd);
        write!(
            to,
            "the worktree of session {session} is coming back at {cwd}"
        )
    }
}

/// Why a worktree did not come back.
#[derive(Debug)]
pub enum NoReturn {
    /// Its machine looked and will not put it back.
    Refused(String),
    Failed(Error),
}

impl fmt::Display for NoReturn {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoReturn::Refused(why) => to.write_str(why),
            NoReturn::Failed(err) => err.fmt(to),
        }
    }
}

impl NoReturn {
    pub fn into_error(self) -> Error {
        match self {
            NoReturn::Refused(why) => Error::new(why),
            NoReturn::Failed(err) => err,
        }
    }
}
