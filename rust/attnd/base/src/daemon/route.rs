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
        bridge::Kind::Rejected(call) if call.reason.contains("session not found") => {
            ptybackend::Error::says(Kind::SessionNotFound, &err.to_string()).into()
        }
        _ => err.into(),
    }
}
