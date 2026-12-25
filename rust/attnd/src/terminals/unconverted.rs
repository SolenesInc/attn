//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["support_snapshot"],
    bridge_channels: &["attach"],
    steps: &[Step::SettleAskTerminals, Step::UpgradeStaleTerminals],
    parts: &[
        (
            "ending the shell that an ask held, once the ask is closed",
            "the shell runs on in no place until its program ends",
        ),
        (
            "replacing a running terminal host with a newer build",
            "terminals stay on the host that started them until they end",
        ),
    ],
    ..Unconverted::NOTHING
};
