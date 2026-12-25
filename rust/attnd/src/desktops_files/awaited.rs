use attn_foundation::setting;
use attn_protocol::{
    ReviewSentMessage, TileDocument, TileDocumentReadMessage, TileDocumentWriteMessage,
    TileDocumentWriteResultMessage,
};
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

impl Daemon {
    /// Forgets the cached files when they came from another home. No file is cached yet.
    pub async fn file_cache_belongs_to(&self, _: &str) {}

    /// Forgets the cached files of profiles that are gone. No file is cached yet.
    pub async fn forget_files_of_deleted_profiles(&self) {}

    pub fn open_sent_files_enabled(&self) -> bool {
        self.on(&setting::OPEN_SENT_FILES_ENABLED)
    }

    /// What opens each type of file in the profile, as chosen and as modules declare. Neither is read yet.
    pub async fn file_openers_setting(&self, _: &str) -> String {
        String::new()
    }

    /// Forgets the cached files when they came from another home. No file is cached yet.
    pub async fn file_cache_belongs_to(&self, _: &str) {}

    pub async fn review_sent(&self, _: &CancelCtx, _: ReviewSentMessage) -> Result<(), String> {
        Err("this daemon does not record sent reviews yet".to_owned())
    }

    pub async fn call_tile_document_read(
        &self,
        _: &CancelCtx,
        _: TileDocumentReadMessage,
    ) -> Result<TileDocument, String> {
        Err("this daemon reads no document of another machine yet".to_owned())
    }

    pub async fn call_tile_document_write(
        &self,
        _: &CancelCtx,
        _: TileDocumentWriteMessage,
    ) -> Result<TileDocumentWriteResultMessage, String> {
        Err("this daemon writes no document of another machine yet".to_owned())
    }

    pub async fn sync_local_written_tile_document(&self, _path: &str, _content: &str, _hash: &str) {
    }

    pub async fn record_written_tile_document(
        &self,
        _host: &str,
        _path: &str,
        _profile: &str,
        _content: &str,
        _hash: &str,
        _version: i64,
    ) {
    }
}