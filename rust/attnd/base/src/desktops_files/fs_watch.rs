use std::sync::Arc;

use attn_documents::notebook::{SelfWrite, Watcher};
use attn_rt::files::Fs;

use attnd_macros::methods;
use attnd_state::desktops_files::fs_watch::WatchKey;

#[methods]
impl WatchKey {
    fn is_file(&self) -> bool {
        !self.path.is_empty()
    }
}

/// Runs the write while each of the watches is held, one inside the other.
pub fn mutate_within(
    fs: &Fs,
    watchers: &[Arc<Watcher>],
    write: &mut dyn FnMut(&Fs) -> Vec<SelfWrite>,
) -> Vec<SelfWrite> {
    let Some((watcher, inner)) = watchers.split_first() else {
        return write(fs);
    };
    let mut writes = Vec::new();
    watcher.mutate(fs, |fs| {
        writes = mutate_within(fs, inner, write);
        writes.clone()
    });
    writes
}
