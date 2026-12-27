use attn_foundation::who::{Actor, MemberKey};
use attn_git::checkout::Admission;
use attn_protocol::{Session, SessionID};

use crate::conversations::session_reopen::WorktreeReturn;
use crate::garden::error::Error;

/// The session that works on a seed after a resume.
pub struct SeedResumed {
    pub session: SessionID,
    pub profile: String,
    pub already_running: bool,
}

/// Who brings an agent back.
pub enum ResumeCause {
    /// Somebody asked, so the agent also takes the seed.
    Asked(Option<Actor>),
    /// Mail for the tender arrived. The seed is its already.
    Mail,
}

/// Why an agent did not come back, by what the one who asked does next.
pub enum ResumeError {
    /// It cannot come back until something about the seed changes.
    Blocked(Error),
    /// Its folder could not be looked at.
    DirectoryUnchecked(Error),
    /// Its worktree has to be put back first.
    Returning(Box<WorktreeReturn>),
    /// Its folder was not admitted for a start.
    NotAdmitted(Error),
    Failed(Error),
}

impl<E: Into<Error>> std::convert::From<E> for ResumeError {
    fn from(err: E) -> ResumeError {
        ResumeError::Failed(err.into())
    }
}

/// An agent that may come back now.
pub enum Admitted {
    Member(MemberKey),
    Running(Box<Session>),
    Closed(Box<ClosedAgent>),
}

/// An agent to open again, with the folder that was admitted for it.
pub struct ClosedAgent {
    pub session: SessionID,
    pub profile: String,
    pub start: Admission,
}
