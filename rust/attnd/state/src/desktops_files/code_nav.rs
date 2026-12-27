use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_network::codenav::Manager;
use parking_lot::Mutex;

/// The files outside a review's repository that an answer named to its reader.
#[derive(Default)]
pub struct OutsideFiles(pub Mutex<HashMap<String, HashSet<String>>>);

pub struct CodeNavigation {
    pub folder: String,
    pub servers: Arc<Manager>,
    pub outside: OutsideFiles,
}
