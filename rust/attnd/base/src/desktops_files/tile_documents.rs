use attn_protocol::TileDocumentVersion;

use attnd_macros::methods;
use attnd_state::desktops_files::tile_documents::{TileDocumentWatch, WatchedDocuments};

#[methods]
impl WatchedDocuments {
    fn bump(&mut self, paths: &[String]) -> Vec<TileDocumentVersion> {
        let mut changed = Vec::new();
        for path in paths {
            if let Some(document) = self.by_path.get_mut(path) {
                self.versions += 1;
                document.version = self.versions;
                changed.push(TileDocumentVersion {
                    path: path.clone(),
                    version: self.versions,
                });
            }
        }
        changed
    }
}

#[methods]
impl TileDocumentWatch {
    pub async fn bump(&self, paths: &[String]) -> Vec<TileDocumentVersion> {
        self.documents.lock().await.bump(paths)
    }
}
