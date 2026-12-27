use std::sync::Arc;

use attn_documents::notebook::{SelfWrite, Watcher};
use attn_rt::files;
use attn_rt::files::Fs;

use attnd_base::desktops_files::fs_watch::mutate_within;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Writes under the root while its watches are held, so that they do not report what attn wrote.
    pub async fn mutate_root<T: Send + 'static>(
        &self,
        root: &str,
        write: impl FnOnce(&Fs) -> (T, Vec<SelfWrite>) + Send + 'static,
    ) -> T {
        let mut held: Vec<(String, Arc<Watcher>)> = {
            let watches = &self.desktops_files.watches;
            let _opening = watches.opening.lock(root.to_owned()).await;
            let watchers = watches.watchers.lock().await;
            let of_root = watchers.iter().filter(|(key, _)| key.root == root);
            of_root
                .map(|(key, watcher)| (key.path.clone(), watcher.clone()))
                .collect()
        };
        held.sort_by(|(a, _), (b, _)| a.cmp(b));
        let held: Vec<Arc<Watcher>> = held.into_iter().map(|(_, watcher)| watcher).collect();
        files::outside(move |fs| {
            let (mut write, mut answer) = (Some(write), None);
            mutate_within(fs, &held, &mut |fs| {
                let write = write.take().expect("a write runs once");
                let (value, writes) = write(fs);
                answer = Some(value);
                writes
            });
            answer.expect("the innermost watch ran the write")
        })
        .await
    }
}
