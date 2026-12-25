use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;

use attn_documents::fsdoc;
use attn_documents::notebook::{SelfWrite, Watcher};
use attn_foundation::setting;
use attn_protocol::{
    FsChangedMessage, ReviewSentMessage, TileDocument, TileDocumentReadMessage,
    TileDocumentWriteMessage, TileDocumentWriteResultMessage,
};
use attn_rt::files::{self, Fs};
use attn_rt::{BoxFuture, CancelCtx};

use crate::daemon::{Daemon, canonicalize_for_comparison};

/// A folder that is the same whatever path leads to it.
pub struct FolderOnDisk {
    path: String,
    file: Option<(u64, u64)>,
}

fn file_at(fs: &Fs, path: &Path) -> Option<(u64, u64)> {
    let info = fs.metadata(path).ok()?;
    Some((info.dev(), info.ino()))
}

impl FolderOnDisk {
    pub fn at(fs: &Fs, root: &str) -> FolderOnDisk {
        let path = canonicalize_for_comparison(fs, root);
        FolderOnDisk {
            file: file_at(fs, path.as_ref()),
            path,
        }
    }

    /// Whether the path is the folder or lies in it.
    pub fn holds(&self, fs: &Fs, path: &str) -> bool {
        Path::new(path).ancestors().any(|folder| {
            folder == Path::new(&self.path)
                || self.file.is_some() && file_at(fs, folder) == self.file
        })
    }
}

/// The watches of the Notebook folders. The folders that a client asks to watch come with the commands of files.
#[derive(Default)]
pub struct WatchedFolders(tokio::sync::Mutex<HashMap<String, Arc<Watcher>>>);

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

    pub async fn review_sent(&self, _: &CancelCtx, _: ReviewSentMessage) -> Result<(), String> {
        Err("this daemon does not record sent reviews yet".to_owned())
    }

    pub fn fs_store(&self, root: &str) -> fsdoc::Store {
        fsdoc::Store::new(root)
    }

    pub async fn ensure_notebook_watcher(self: &Arc<Self>, root: &str) {
        if self.life.done().is_cancelled() {
            return;
        }
        let folder = root.to_owned();
        if !files::outside(move |fs| fs.metadata(folder).is_ok_and(|found| found.is_dir())).await {
            return;
        }
        let mut watched = self.watched_folders.0.lock().await;
        if watched.contains_key(root) {
            return;
        }
        let (weak, folder) = (Arc::downgrade(self), root.to_owned());
        let changed = move |paths: Vec<String>| -> BoxFuture<()> {
            let (weak, folder) = (weak.clone(), folder.clone());
            Box::pin(async move {
                if let Some(d) = weak.upgrade() {
                    d.root_changed(&folder, &paths).await;
                }
            })
        };
        match Watcher::new(&self.life, &self.clock, root, fsdoc::clean_path, changed).await {
            Ok(watcher) => drop(watched.insert(root.to_owned(), Arc::new(watcher))),
            Err(err) => self.logf(&format!("notebook watcher: failed to watch {root}: {err}")),
        }
    }

    /// Ends the watches of the folders that no profile has as its Notebook any more.
    pub async fn prune_root_watchers(&self) {
        let kept = self.notebook_roots().await;
        let stale: Vec<_> = {
            let mut watched = self.watched_folders.0.lock().await;
            watched.extract_if(|root, _| !kept.contains(root)).collect()
        };
        for (_, watcher) in stale {
            watcher.close().await;
        }
    }

    /// Writes under the root while its watch is held, so that the watch does not report what attn wrote.
    pub async fn mutate_root<T: Send + 'static>(
        &self,
        root: &str,
        write: impl FnOnce(&Fs) -> (T, Vec<SelfWrite>) + Send + 'static,
    ) -> T {
        let watcher = self.watched_folders.0.lock().await.get(root).cloned();
        files::outside(move |fs| {
            let Some(watcher) = watcher else {
                return write(fs).0;
            };
            let mut answer = None;
            watcher.mutate(fs, |fs| {
                let (value, writes) = write(fs);
                answer = Some(value);
                writes
            });
            answer.expect("the watcher ran the write")
        })
        .await
    }

    pub async fn broadcast_fs_changed(&self, root: &str, origin: &str, paths: &[String]) {
        if !self.is_notebook_root(root).await {
            return;
        }
        let message = FsChangedMessage {
            origin: origin.to_owned(),
            paths: paths.to_vec(),
            root: root.to_owned(),
            ..FsChangedMessage::default()
        };
        let mut roots: HashMap<String, String> = HashMap::new();
        for client in self.hub.clients() {
            let profile = client.selected_profile();
            if !roots.contains_key(&profile) {
                let own = self.notebook_root(&profile).await.unwrap_or_default();
                roots.insert(profile.clone(), own);
            }
            if roots[&profile] == root {
                self.send_to_client(&client, &message);
            }
        }
    }

    /// Shows the file at its new path in the tiles that show it.
    pub async fn move_file_tiles(
        &self,
        _profile: &str,
        _from: &str,
        _to: &str,
    ) -> Result<(), String> {
        Ok(())
    }

    pub async fn allowed_document_write(&self, _profile: &str, path: &str) -> Result<(), String> {
        Err(format!(
            "{path} is outside the Notebook, and this daemon opens only what is inside it yet"
        ))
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
