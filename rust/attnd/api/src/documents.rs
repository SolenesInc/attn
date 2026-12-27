pub mod doc_backing;
pub mod doc_collab;
pub mod live_doc;
pub mod live_docs;
pub mod notebook_sync;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::documents::OpenDocuments;

#[methods]
impl OpenDocuments {
    pub fn live_count(&self) -> usize {
        self.live.count()
    }
}
