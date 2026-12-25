//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    catalog: &[
        "agent attachment",
        "agent close",
        "agent inbox",
        "agent msg",
        "agent msg-status",
        "agent peek",
        "agent reload",
        "chat place",
        "guide",
        "session instructions",
        "skill",
        "workflow install",
    ],
    bridge_channels: &["courier"],
    http: &["/agents", "/mcp"],
    steps: &[
        Step::AgentKey,
        Step::PauseInbox,
        Step::RecoverInbox,
        Step::RecoverInboxAfterRestart,
    ],
    ..Unconverted::NOTHING
};
