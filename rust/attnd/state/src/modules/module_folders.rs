use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::sync::Arc;

use attn_documents::notebook::Watcher;
use attn_rt::KeyedLocks;
use parking_lot::Mutex;

use crate::modules::module_data::ModuleKey;

/// The home's watch on each module's folder. Whatever changes a module waits for its turn, one at a time for that module,
/// so none meets a take halfway. A module is set up once its folder's first take has ended, and no program of it runs
/// before.
#[derive(Default)]
pub struct ModuleFolders {
    pub turns: Arc<KeyedLocks<ModuleKey>>,
    pub known: Mutex<Known>,
}

#[derive(Default)]
pub struct Known {
    pub saved: HashSet<ModuleKey>,
    pub set_up: HashSet<ModuleKey>,
    /// Set up, and its programs were started.
    pub started: HashSet<ModuleKey>,
    pub watches: HashMap<ModuleKey, Arc<ModuleWatch>>,
    pub taken: HashSet<ModuleKey>,
}

/// Holds the watched folder open, so a folder made again in its place is never the same file, and a watch left on a
/// deleted folder shows.
pub struct ModuleWatch {
    pub watcher: Watcher,
    pub _folder: File,
    pub file: (u64, u64),
}
