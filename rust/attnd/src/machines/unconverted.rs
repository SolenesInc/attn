//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "add_outpost",
        "agent_catalog",
        "connect_outpost_in_terminal",
        "harness_logo",
        "harness_models",
        "machine_processes",
        "machine_signal",
        "machines_read",
        "remove_outpost",
        "repair_outpost",
        "update_outpost",
    ],
    machine: &[
        "apply_monitor_view",
        "machine_processes",
        "machine_signal",
        "machine_vitals",
        "retry_home",
    ],
    http: &["/ws/machine"],
    catalog: &["machine ls", "machine ps"],
    bridge_channels: &["attn-app", "call", "copy", "forward", "input", "recover"],
    steps: &[
        Step::ConfigureHomeDial,
        Step::ConfigureOutposts,
        Step::DropStaleCopyBeforeStart,
        Step::ReconcileOutpostCommandTerminals,
        Step::StartBridgeSocket,
        Step::StartReverseBridgeSocket,
    ],
    parts: &[(
        "keying the copies and the Notebook sync state of a home on its home id (adoptHomeID)",
        "a daemon that joined its home before homes had ids keeps the old keys",
    )],
    ..Unconverted::NOTHING
};
