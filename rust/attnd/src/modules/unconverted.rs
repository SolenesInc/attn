//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["surface_action"],
    socket: &["surface_stream"],
    catalog: &[
        "artifact list",
        "artifact publish",
        "artifact show",
        "artifact withdraw",
        "surface close",
        "surface guide",
        "surface ls",
        "surface open",
        "surface press",
        "surface read",
        "surface shot",
    ],
    gateway: &["artifact_comment"],
    bridge_channels: &["artifact"],
    steps: &[Step::SweepOrphanSurfaceTiles],
    ..Unconverted::NOTHING
};
