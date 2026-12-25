//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["support_snapshot"],
    machine: &["codex_machine"],
    bridge_channels: &["attach"],
    steps: &[Step::SettleAskTerminals, Step::UpgradeStaleTerminals],
    parts: &[
        (
            "terminals held by an ask or a chat sign-in",
            "the start is refused, naming the holder",
        ),
        (
            "replacing a running terminal host with a newer build",
            "terminals stay on the host that started them until they end",
        ),
    ],
    ..Unconverted::NOTHING
};
