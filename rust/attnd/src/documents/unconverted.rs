//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "doc_block_close",
        "doc_block_comment",
        "doc_block_op",
        "doc_block_open",
        "doc_block_reply",
        "doc_collab_get",
        "doc_collab_set",
        "doc_convert",
        "doc_copy_to_notebook",
        "doc_export_markdown",
        "doc_thread_act",
        "document_refine",
        "live_doc_close",
        "live_doc_op",
        "live_doc_open",
        "live_doc_refine",
        "live_doc_revert",
        "live_doc_review",
        "live_doc_suggestion",
        "markdown_annotations_get",
        "markdown_annotations_save",
        "markdown_annotations_submit",
        "session_annotations_submit",
    ],
    machine: &[
        "notebook_folders",
        "notebook_sync_report",
        "notebook_sync_verdict",
    ],
    catalog: &[
        "doc comment",
        "doc edit",
        "doc patch",
        "doc read",
        "doc reply",
        "doc threads",
        "journal append",
    ],
    bridge_channels: &["notebook"],
    steps: &[Step::ConfigureNotebookSync],
    settings: &[&setting::NOTEBOOK_AGENT_EDITS],
    ..Unconverted::NOTHING
};
