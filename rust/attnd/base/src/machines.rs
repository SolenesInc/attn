pub mod app_relay;
pub mod awaited;
pub mod bridge_session;
pub mod bridge_socket;
pub mod forward;
pub mod outpost_terminal;
pub mod outpost_update;
pub mod outposts;
pub mod ws_outposts;

use attn_protocol::{MachineReading, OutpostReach};
use attn_rt::clock::FuncTimer;
use attn_rt::{CancelCtx, CancelGuard};

use crate::pausepoints::MACHINE_ANSWERED;

pub const HERE: &str = "here";

pub const RECOVERABLE: &str = "recoverable";

pub const WORKING: &str = "working";

/// Why a machine that is not within reach does not answer.
pub fn unanswered_reason(reach: &str) -> Option<&'static str> {
    match OutpostReach::parse_known(reach) {
        Some(OutpostReach::Connecting) => Some("the bridge is connecting"),
        Some(OutpostReach::Unreachable) => Some("the bridge is down"),
        _ => None,
    }
}

/// Ends a call to a machine that takes too long. Dropping it ends the call as well.
pub struct Answering {
    pub ctx: CancelCtx,
    pub _cancel: CancelGuard,
    pub _deadline: FuncTimer,
}

pub fn answered_point(kind: &str, reading: &MachineReading) -> String {
    let machine = match &reading.reach[..] {
        HERE => HERE,
        _ => &reading.id,
    };
    format!("{MACHINE_ANSWERED}:{kind}:{machine}")
}
