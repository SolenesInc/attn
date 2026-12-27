use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::notebook::Watcher;
use attn_rt::keyed::KeyedLocks;
use parking_lot::Mutex;

use crate::daemon::websocket::WsClient;

/// A folder with all it holds, or one file directly in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WatchKey {
    pub root: String,
    /// Empty for the whole folder.
    pub path: String,
}

pub struct Asked {
    pub client: Arc<WsClient>,
    pub times: usize,
}

/// Who asked to watch what. A watch goes once nobody asks for it and it is no Notebook folder.
#[derive(Default)]
pub struct FsWatches {
    pub refs: Mutex<HashMap<WatchKey, HashMap<u64, Asked>>>,
    /// Held while a watch of the folder opens, so that two callers do not open it twice and no write goes unnoticed as ours.
    pub opening: KeyedLocks<String>,
    /// Never held while a watch opens or closes.
    pub watchers: tokio::sync::Mutex<HashMap<WatchKey, Arc<Watcher>>>,
}
