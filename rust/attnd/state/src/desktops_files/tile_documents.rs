use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_rt::clock::FuncTimer;

/// What tells one state of a file from another. The times are the clock's own, not of day.
#[derive(Clone, Default)]
pub struct ContentSig {
    pub modified: (i64, i64),
    pub size: u64,
    pub missing: bool,
    pub hash: Option<String>,
    pub hashed_at: Duration,
}

#[derive(Default)]
pub struct WatchedDocument {
    pub sig: ContentSig,
    /// The files that a review shows parts of.
    pub shown: HashMap<String, ContentSig>,
    pub version: i64,
}

#[derive(Default)]
pub struct WatchedDocuments {
    pub versions: i64,
    pub by_path: HashMap<String, WatchedDocument>,
    /// None while no tile shows a document from here.
    pub poll: Option<FuncTimer>,
}

/// The documents that the home's tiles show from here. The lock is held while the files are read, as in Go, by the thread
/// that reads them.
#[derive(Default)]
pub struct TileDocumentWatch {
    pub documents: Arc<tokio::sync::Mutex<WatchedDocuments>>,
}
