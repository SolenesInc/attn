use attn_foundation::command::HandlerError;
use attn_protocol::{DelegateMessage, DelegationOperation, DelegationOperationState};

use crate::daemon::command_scope::profile_asked;

/// The source of the notice that tells a worker that the user closed one it created.
pub const WORKER_CLOSED_SOURCE: &str = "worker-closed";

/// Why a wait for an operation ended without it.
#[derive(Debug)]
pub enum WaitEnded {
    CallerGone,
    Stopping,
    Refused(HandlerError),
}

impl<E: Into<HandlerError>> std::convert::From<E> for WaitEnded {
    fn from(err: E) -> WaitEnded {
        WaitEnded::Refused(err.into())
    }
}

const FIRST_TURN: &str = "'s first turn";

/// The progress of an operation whose agent is up and has not taken a turn.
pub fn awaiting_first_turn(agent: &str) -> String {
    format!("waiting for {agent}{FIRST_TURN}")
}

/// Whether the agent is up, or the operation ended.
pub fn started(operation: &DelegationOperation) -> bool {
    settled(operation) || operation.progress.contains(FIRST_TURN)
}

pub fn settled(operation: &DelegationOperation) -> bool {
    !matches!(
        operation.state,
        DelegationOperationState::Accepted | DelegationOperationState::Preparing
    )
}

pub fn accepted_profile(request: &DelegateMessage) -> &str {
    profile_asked(&request.profile_id).as_str()
}
