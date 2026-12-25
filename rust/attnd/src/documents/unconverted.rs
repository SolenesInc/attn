//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    machine: &[
        "notebook_folders",
        "notebook_sync_report",
        "notebook_sync_verdict",
    ],
    bridge_channels: &["notebook"],
    steps: &[Step::ConfigureNotebookSync],
    parts: &[(
        "syncing the Notebook with outposts",
        "each machine keeps its own Notebook, and a change on one does not reach another",
    )],
    ..Unconverted::NOTHING
};
