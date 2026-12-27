use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::{Notify, mpsc};

pub struct TileWait {
    pub profile: String,
    /// The full name of the tile.
    pub tile: String,
    pub module: String,
    pub event: String,
    pub heard: mpsc::Sender<Value>,
    pub recheck: Notify,
}

#[derive(Default)]
pub struct TileWaits(pub Mutex<Vec<Arc<TileWait>>>);
