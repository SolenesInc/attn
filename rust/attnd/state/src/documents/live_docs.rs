use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_documents::livedoc::Collab;
use parking_lot::Mutex;

use crate::daemon::websocket::WsClient;
use crate::documents::doc_backing::DocBacking;
use crate::documents::live_doc::LiveDoc;

#[derive(Clone)]
pub struct CollabEntry {
    pub backing: DocBacking,
    pub collab: Collab,
}

pub struct Open {
    pub doc: LiveDoc,
    pub backing: DocBacking,
    pub members: HashMap<String, Arc<WsClient>>,
    pub joined: usize,
    pub holds: usize,
    pub closing: bool,
}

#[derive(Default)]
pub struct Registry {
    pub by_path: HashMap<String, String>,
    pub by_id: HashMap<String, Open>,
    pub opened: usize,
    pub collabs: HashMap<String, CollabEntry>,
    pub collab_generation: u64,
    pub collabs_hydrated: bool,
    pub collab_touched: HashSet<String>,
}

pub struct Gone {
    pub root: String,
    pub under: String,
    pub written: String,
    pub due: SystemTime,
}

#[derive(Default)]
pub struct Waiting {
    pub by_path: HashMap<String, Gone>,
    pub armed: bool,
}

#[derive(Default)]
pub struct LiveDocs {
    pub registry: Mutex<Registry>,
    pub gone: Mutex<Waiting>,
}
