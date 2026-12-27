use attn_foundation::command::HandlerError;
use attn_garden::crew::Member;
use attn_protocol::{SessionID, SessionKind};
use attn_rt::BoxFuture;

/// How a start of a member differs from one that a garden notification brings about.
#[derive(Default)]
pub struct CrewStartRequest {
    /// Who asked for it, as the announcement names them.
    pub requested_by: String,
    /// Whether the user asked for it in the app, which then does not announce it.
    pub user_started: bool,
    /// What the member is told of why it starts.
    pub cause: String,
    /// The id that the session gets, when the caller chose one.
    pub session_id: SessionID,
    pub kind: SessionKind,
}

/// What must succeed once nothing refuses the start any more, and before the member gets its session.
pub type BeforeStart = BoxFuture<Result<(), HandlerError>>;

/// A member as its session is primed, and the text that primes it.
pub struct CrewPriming {
    pub member: Member,
    pub charter: String,
    pub notebook_root: String,
    pub block: String,
}
