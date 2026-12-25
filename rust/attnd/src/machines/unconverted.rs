//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "agent_catalog",
        "connect_outpost_in_terminal",
        "harness_logo",
        "harness_models",
        "machine_load",
    ],
    machine: &["apply_monitor_view", "retry_home"],
    http: &["/ws/machine"],
    bridge_channels: &["attn-app", "call", "copy", "forward", "input", "recover"],
    steps: &[
        Step::ConfigureHomeDial,
        Step::DropStaleCopyBeforeStart,
        Step::StartBridgeSocket,
    ],
    parts: &[
        (
            "each machine's record of its own load over the last hour (machine_load.go)",
            "no machine keeps its load, so the Machines tile's river has no past",
        ),
        (
            "keying the copies and the Notebook sync state of a home on its home id (adoptHomeID)",
            "a daemon that joined its home before homes had ids keeps the old keys",
        ),
        (
            "the sessions of an outpost",
            "this daemon leaves them as its store has them when the outpost connects",
        ),
    ],
    ..Unconverted::NOTHING
};
