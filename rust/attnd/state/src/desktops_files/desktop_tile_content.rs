use std::collections::HashMap;
use std::sync::Arc;

use attn_links::bridge::Conn;
use attn_protocol::ReviewBundle;
use parking_lot::Mutex;
use tokio::sync::Notify;

use crate::desktops_files::tilecontent::TileDocument;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub desktop: String,
    pub tile: String,
}

/// A tile on a client's current desktop whose document the home sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentTile {
    pub key: TileKey,
    pub kind: String,
    pub profile: String,
    pub params: String,
}

/// A document as its machine last answered it.
#[derive(Clone, Default)]
pub struct Held {
    /// Tells it from one that was held for the same document before.
    pub id: u64,
    pub version: i64,
    /// The newest version that its machine reported.
    pub newest: i64,
    pub reading: bool,
    /// Zero until there is something to show. Each change that a tile shows adds one.
    pub serial: u64,
    pub content: String,
    pub hash: String,
    pub review: Option<ReviewBundle>,
    pub err: Option<String>,
    pub annotations: i64,
}

/// What a client was last sent for a tile.
#[derive(PartialEq)]
pub enum Delivered {
    Document(TileDocument, u64),
    Unreadable(String),
}

pub struct Watcher {
    pub changed: Notify,
    pub conn: Option<Conn>,
}

#[derive(Default)]
pub struct Delivery {
    pub ids: u64,
    pub documents: HashMap<TileDocument, Held>,
    pub watching: HashMap<String, Arc<Watcher>>,
    pub delivered: HashMap<u64, HashMap<TileKey, Delivered>>,
}

/// Whoever needs both locks takes this one before a client's arrangements.
#[derive(Default)]
pub struct DesktopTiles {
    pub nudge: Notify,
    pub delivery: Mutex<Delivery>,
}
