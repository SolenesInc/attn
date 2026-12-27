use std::collections::HashMap;

use parking_lot::Mutex;

/// Where the folders that sessions worked in really are. One that is not there is asked for again each time.
#[derive(Default)]
pub struct SessionDirectories(pub Mutex<HashMap<String, String>>);

/// The profiles that made worktrees since the daemon started.
#[derive(Default)]
pub struct WorktreeCreators(pub Mutex<Creators>);

#[derive(Default)]
pub struct Creators {
    pub by_path: HashMap<String, String>,
    pub by_repo: HashMap<String, Vec<String>>,
}
