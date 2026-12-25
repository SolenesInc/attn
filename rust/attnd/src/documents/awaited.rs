use attn_harness::Error;

use crate::daemon::{COMMANDS_INSTEAD, Daemon};

impl Daemon {
    /// Has an open document take what an agent wrote to its file. None is open yet.
    pub async fn live_doc_edited(&self, _session: &str, _path: &str) {}

    /// Records the files that an agent's message links to, for the app's list of files.
    pub async fn report_linked_files(&self, _session: &str, _message: &str) {}

    pub async fn notebook_root(&self, _profile: &str) -> Result<String, Error> {
        Err(format!("the notebook is not converted: {COMMANDS_INSTEAD}").into())
    }
}

/// Live documents. None is open yet.
impl Daemon {}
