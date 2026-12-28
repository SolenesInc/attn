pub mod block_docs;
pub mod doc_backing;
pub mod live_doc;
pub mod live_docs;
pub mod notebook;
pub mod notebook_folders;
pub mod notebook_sync;
pub mod refine;
pub mod sync_engine;

use std::sync::Arc;

/// The documents that are open, and what is known of the Notebook folders.
#[derive(Default)]
pub struct OpenDocuments {
    pub live: live_docs::LiveDocs,
    pub blocks: block_docs::BlockDocs,
    pub notebooks: notebook::Notebooks,
    pub sync: Arc<notebook_sync::NotebookSync>,
    pub converting: tokio::sync::Mutex<()>,
}
