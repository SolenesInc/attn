use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::CancelGuard;
use parking_lot::Mutex;

/// The upload to attn-ingest.
#[derive(Default)]
pub struct Upload {
    /// Held over a whole upload, so nothing withdraws a record that is on its way out.
    pub run: tokio::sync::Mutex<()>,
    pub state: Mutex<UploadState>,
}

#[derive(Default)]
pub struct UploadState {
    pub refusal: String,
    pub retry_at: Option<SystemTime>,
    pub cancel: Option<Arc<CancelGuard>>,
}
