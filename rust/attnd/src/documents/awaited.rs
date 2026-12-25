use crate::daemon::Daemon;

/// Live documents. None is open yet.
impl Daemon {
    pub async fn live_doc_edited(&self, _: &str, _: &str) {}
}
