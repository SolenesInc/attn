//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "doc_block_close",
        "doc_block_comment",
        "doc_block_op",
        "doc_block_open",
        "doc_block_reply",
        "doc_convert",
        "doc_copy_to_notebook",
        "doc_export_markdown",
    ],
    catalog: &["doc patch", "doc read"],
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
