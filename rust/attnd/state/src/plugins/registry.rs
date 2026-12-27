use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_adapters::plugin::rpc::Connection;
use attn_harness::harness::PluginDriver;
use parking_lot::RwLock;
use tokio::sync::watch;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceHandler {
    pub plugin: String,
    pub timeout: Duration,
}

/// The plugins that are connected, and what each one handles.
pub struct Registry {
    pub connected: RwLock<Connected>,
    pub changed: watch::Sender<()>,
}

#[derive(Default)]
pub struct Connected {
    pub plugins: HashMap<String, Arc<Connection>>,
    pub surfaces: HashMap<String, Vec<SurfaceHandler>>,
    pub drivers: BTreeMap<String, PluginDriver>,
    pub priorities: HashMap<String, i64>,
}
