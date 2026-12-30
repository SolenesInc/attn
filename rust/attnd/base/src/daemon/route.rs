use attn_links::bridge;
use attn_rt::receive::PartError;
use attn_terminals::ptybackend;
use attn_terminals::ptybackend::Kind;
use serde::Serialize;

/// The name of the bridge channel that carries a call.
pub const BRIDGE_CALL: &str = "call";

/// The answer of a part that only says that it is done, as Go's empty struct.
#[derive(Default, Serialize, serde::Deserialize)]
pub struct Nothing {}

/// What an outpost says of a terminal it no longer has is the same error as for one that is gone here.
pub fn terminal_bridge_error(err: bridge::Error) -> PartError {
    match err.kind() {
        bridge::Kind::Rejected(call) if call.is_session_not_found() => {
            ptybackend::Error::says(Kind::SessionNotFound, &err.to_string()).into()
        }
        _ => err.into(),
    }
}

pub fn call_error_code(err: &PartError) -> bridge::CallErrorCode {
    let local = attn_harness::cause::<ptybackend::Error>(&**err)
        .is_some_and(|err| err.is(Kind::SessionNotFound));
    let relayed = attn_harness::cause::<bridge::Error>(&**err)
        .and_then(bridge::Error::call_rejected)
        .is_some_and(bridge::CallRejected::is_session_not_found);
    if local || relayed {
        bridge::CallErrorCode::SessionNotFound
    } else {
        bridge::CallErrorCode::Other
    }
}
