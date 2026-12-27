use attn_foundation::command::HandlerError;
use attn_git::checkout::Admission;
use attn_protocol::SessionReopenResult;

use crate::sessions::session_profile::{LaunchPlacement, Placed};

pub type Result<T> = std::result::Result<T, HandlerError>;

/// What a session is opened again with, in a folder that was admitted for it.
pub struct ReopenPlan {
    pub session: String,
    pub start: Admission,
    /// The new name of the session, or "" to keep its own.
    pub label: String,
    /// The profile of the session, or "" to look it up.
    pub profile: String,
    pub starts_launching: bool,
    /// The item whose launch desktop takes a session that has no place on a desktop any more.
    pub item: LaunchPlacement,
    /// Where such a session goes instead.
    pub beside: Option<LaunchPlacement>,
}

/// A session that is open again, or was open all along.
pub struct Reopened {
    pub session: String,
    pub profile: String,
    pub already_running: bool,
    pub placed: Option<Placed>,
}

pub struct Outcome {
    pub result: SessionReopenResult,
    pub placed: Option<Placed>,
}
