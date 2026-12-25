use attn_foundation::setting;
use attn_protocol::{
    ReviewSentMessage, TileDocument, TileDocumentReadMessage, TileDocumentWriteMessage,
    TileDocumentWriteResultMessage,
};
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

impl Daemon {
    pub fn open_sent_files_enabled(&self) -> bool {
        self.on(&setting::OPEN_SENT_FILES_ENABLED)
    }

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
