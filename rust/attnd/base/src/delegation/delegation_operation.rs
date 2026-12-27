use attn_foundation::command::HandlerError;
use attn_protocol::DelegationOperation;

const ACCEPTED: &str = "accepted";

pub const PREPARING: &str = "preparing";

/// Why a wait for an operation ended without it.
#[derive(Debug)]
pub enum WaitEnded {
    CallerGone,
    Refused(HandlerError),
}

impl<E: Into<HandlerError>> std::convert::From<E> for WaitEnded {
    fn from(err: E) -> WaitEnded {
        WaitEnded::Refused(err.into())
    }
}

pub fn settled(operation: &DelegationOperation) -> bool {
    operation.state != ACCEPTED && operation.state != PREPARING
}
