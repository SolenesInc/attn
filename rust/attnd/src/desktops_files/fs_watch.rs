//! The folders and files that somebody is told the changes of: every Notebook folder, and what a client asks to watch.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_documents::fsdoc;
use attn_documents::notebook::{SelfWrite, Watcher};
use attn_protocol::{
    FsChangedMessage, FsUnwatchMessage, FsUnwatchResultMessage, FsWatchMessage,
    FsWatchResultMessage,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::keyed::KeyedLocks;
use attn_rt::receive::{Beside, From, Recovery, Rules};
use attn_rt::{BoxFuture, CancelCtx};
use parking_lot::Mutex;

use super::fs::of_shown_profile;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

/// Go's own number.
const MAX_FS_WATCHERS: usize = 16;

/// A folder with all it holds, or one file directly in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WatchKey {
    root: String,
    /// Empty for the whole folder.
    path: String,
}

impl WatchKey {
    fn of_root(root: &str) -> WatchKey {
        WatchKey {
            root: root.to_owned(),
            path: String::new(),
        }
    }

    fn is_file(&self) -> bool {
        !self.path.is_empty()
    }
}

struct Asked {
    client: Arc<WsClient>,
    times: usize,
}

type Heard = Vec<(Arc<WsClient>, Vec<String>)>;

/// Who asked to watch what. A watch goes once nobody asks for it and it is no Notebook folder.
#[derive(Default)]
pub struct FsWatches {
    refs: Mutex<HashMap<WatchKey, HashMap<u64, Asked>>>,
    /// Held while a watch of the folder opens, so that two callers do not open it twice and no write goes unnoticed as ours.
    opening: KeyedLocks<String>,
    /// Never held while a watch opens or closes.
    watchers: tokio::sync::Mutex<HashMap<WatchKey, Arc<Watcher>>>,
}

impl FsWatches {
    /// `shown` ends when the client leaves or turns to another profile, just before its watches are dropped. After that
    /// nothing is added.
    fn add(&self, client: &Arc<WsClient>, shown: &CancelCtx, key: &WatchKey) -> Result<(), String> {
        let mut refs = self.refs.lock();
        if shown.err().is_some() {
            return Ok(());
        }
        if !refs.contains_key(key) {
            let roots: HashSet<&String> = refs.keys().map(|key| &key.root).collect();
            if !roots.contains(&key.root) && roots.len() >= MAX_FS_WATCHERS {
                return Err("too many watched roots".to_owned());
            }
        }
        let asked = refs.entry(key.clone()).or_default();
        let asked = asked.entry(client.id).or_insert_with(|| Asked {
            client: client.clone(),
            times: 0,
        });
        asked.times += 1;
        Ok(())
    }

    /// Whether nobody asks for it any more.
    fn drop_one(&self, client: &WsClient, key: &WatchKey) -> bool {
        let mut refs = self.refs.lock();
        let Some(asked) = refs.get_mut(key) else {
            return false;
        };
        match asked.get_mut(&client.id) {
            Some(own) if own.times > 1 => own.times -= 1,
            _ => drop(asked.remove(&client.id)),
        }
        let released = asked.is_empty();
        if released {
            refs.remove(key);
        }
        released
    }

    /// Whether nobody asks any more for something that the client watched.
    fn drop_client(&self, client: &WsClient) -> bool {
        let mut released = false;
        self.refs.lock().retain(|_, asked| {
            let held = asked.remove(&client.id).is_some();
            released |= held && asked.is_empty();
            !asked.is_empty()
        });
        released
    }

    fn is_asked(&self, key: &WatchKey) -> bool {
        self.refs.lock().contains_key(key)
    }

    /// Who hears of the changed paths below the root, and of which. One who watches the whole folder hears of all.
    fn heard_by(&self, root: &str, paths: &[String]) -> Heard {
        let rescan = paths.iter().any(|path| path == ".");
        let mut heard: HashMap<u64, (Arc<WsClient>, Vec<String>)> = HashMap::new();
        let refs = self.refs.lock();
        for (key, asked) in refs.iter().filter(|(key, _)| key.root == root) {
            if !key.is_file() || !(rescan || paths.contains(&key.path)) {
                continue;
            }
            for (id, asked) in asked {
                let (_, own) = heard
                    .entry(*id)
                    .or_insert_with(|| (asked.client.clone(), Vec::new()));
                own.push(key.path.clone());
            }
        }
        for (_, own) in heard.values_mut() {
            own.sort();
        }
        for (id, asked) in refs.get(&WatchKey::of_root(root)).into_iter().flatten() {
            heard.insert(*id, (asked.client.clone(), paths.to_vec()));
        }
        heard.into_values().collect()
    }

    /// Who asked for the file and does not hear of it through its folder.
    fn heard_of_file(&self, key: &WatchKey, paths: &[String]) -> Heard {
        let refs = self.refs.lock();
        let of_root = refs.get(&WatchKey::of_root(&key.root));
        let asked = refs.get(key).into_iter().flatten();
        asked
            .filter(|(id, _)| !of_root.is_some_and(|root| root.contains_key(id)))
            .map(|(_, asked)| (asked.client.clone(), paths.to_vec()))
            .collect()
    }
}

/// Runs the write while each of the watches is held, one inside the other.
fn mutate_within(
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

fn clean_watch_path(raw: Option<&str>) -> Result<String, String> {
    let raw = raw.unwrap_or_default().trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    let clean = fsdoc::clean_path(raw)?;
    match clean.contains('/') {
        true => Err("fs_watch path must name a file directly inside root".to_owned()),
        false => Ok(clean),
    }
}

pub fn register(f: &mut Features) {
    let served = Recovery::Served;
    f.commands.app(
        Daemon::fs_watch,
        Beside,
        of_shown_profile(),
        served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::fs_unwatch,
        Beside,
        of_shown_profile(),
        served,
        Rules::default(),
    );
    f.client_gone(|d, client| async move { d.drop_fs_watch_client(&client).await });
    f.left_profile(|d, client| async move { d.drop_fs_watch_client(&client).await });
}

impl Daemon {
    async fn shows_notebook_root(&self, profile_id: &str, root: &str) -> bool {
        let own = self.notebook_root(profile_id).await;
        own.is_ok_and(|own| own == root)
    }

    async fn watch_key(
        &self,
        from: &From<Self>,
        root: Option<&str>,
        path: Option<&str>,
    ) -> Result<WatchKey, String> {
        let root = self.resolve_fs_root(from, root).await?;
        let path = clean_watch_path(path)?;
        Ok(WatchKey { root, path })
    }

    async fn fs_watch(self: Arc<Self>, from: From<Self>, msg: FsWatchMessage) {
        let watched = self.start_fs_watch(&from, &msg).await;
        let answer = FsWatchResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            success: watched.is_ok(),
            error: watched.as_ref().err().cloned(),
            root: watched.ok(),
            ..FsWatchResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn start_fs_watch(
        self: &Arc<Self>,
        from: &From<Self>,
        msg: &FsWatchMessage,
    ) -> Result<String, String> {
        let key = self
            .watch_key(from, msg.root.as_deref(), msg.path.as_deref())
            .await?;
        let named = filepath::join(&[&key.root, &key.path]);
        self.refuse_other_profiles_notebook(&from.profile, &named)
            .await?;
        if !self.shows_notebook_root(&from.profile, &key.root).await {
            let watches = &self.desktops_files.watches;
            watches.add(&from.client, &from.ctx, &key)?;
            if let Err(err) = self.ensure_watcher(&key).await {
                self.drop_fs_watch_ref(&from.client, &key).await;
                return Err(err);
            }
            if from.ctx.err().is_some() {
                self.prune_root_watchers().await;
            }
        }
        Ok(key.root)
    }

    async fn fs_unwatch(self: Arc<Self>, from: From<Self>, msg: FsUnwatchMessage) {
        let key = self
            .watch_key(&from, msg.root.as_deref(), msg.path.as_deref())
            .await;
        if let Ok(key) = &key {
            self.drop_fs_watch_ref(&from.client, key).await;
        }
        let answer = FsUnwatchResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            success: key.is_ok(),
            error: key.as_ref().err().cloned(),
            root: key.ok().map(|key| key.root),
            ..FsUnwatchResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn drop_fs_watch_ref(self: &Arc<Self>, client: &WsClient, key: &WatchKey) {
        if self.desktops_files.watches.drop_one(client, key) {
            self.prune_root_watchers().await;
        }
    }

    async fn drop_fs_watch_client(self: &Arc<Self>, client: &WsClient) {
        if self.desktops_files.watches.drop_client(client) {
            self.prune_root_watchers().await;
        }
    }

    pub async fn send_fs_changed_to_watchers(&self, message: &FsChangedMessage) {
        let watches = &self.desktops_files.watches;
        let heard = watches.heard_by(&message.root, &message.paths);
        self.send_fs_changed_outside_others_notebooks(message, heard)
            .await;
    }

    /// A client that shows the profile of a Notebook hears of it without asking, so its watch adds nothing.
    async fn send_fs_changed_outside_others_notebooks(
        &self,
        message: &FsChangedMessage,
        heard: Heard,
    ) {
        if heard.is_empty() {
            return;
        }
        let is_notebook = self.is_notebook_root(&message.root).await;
        for (client, paths) in heard {
            let profile = client.selected_profile();
            if is_notebook && self.shows_notebook_root(&profile, &message.root).await {
                continue;
            }
            let others = self.notebooks_of_others(&profile).await;
            let root = message.root.clone();
            let paths = files::outside(move |fs| others.without(fs, &root, paths)).await;
            if !paths.is_empty() {
                let narrow = FsChangedMessage {
                    paths,
                    ..message.clone()
                };
                self.send_to_client(&client, &narrow);
            }
        }
    }

    async fn file_changed(self: &Arc<Self>, key: &WatchKey, paths: &[String]) {
        self.notify_open_local_live_docs(&key.root, paths).await;
        let message = FsChangedMessage {
            origin: "external".to_owned(),
            root: key.root.clone(),
            ..FsChangedMessage::default()
        };
        let heard = self.desktops_files.watches.heard_of_file(key, paths);
        self.send_fs_changed_outside_others_notebooks(&message, heard)
            .await;
    }

    async fn open_fs_watch(self: &Arc<Self>, key: &WatchKey) -> Result<Watcher, String> {
        let (weak, watched) = (Arc::downgrade(self), key.clone());
        let changed = move |paths: Vec<String>| -> BoxFuture<()> {
            let (weak, key) = (weak.clone(), watched.clone());
            Box::pin(async move {
                let Some(d) = weak.upgrade() else {
                    return;
                };
                match key.is_file() {
                    true => d.file_changed(&key, &paths).await,
                    false => d.root_changed(&key.root, &paths).await,
                }
            })
        };
        let (life, clock) = (&self.life, &self.clock);
        if key.is_file() {
            let file = filepath::join(&[&key.root, &key.path]);
            return Watcher::new_for_file(life, clock, &file, changed).await;
        }
        Watcher::new(life, clock, &key.root, fsdoc::clean_path, changed).await
    }

    pub async fn ensure_notebook_watcher(self: &Arc<Self>, root: &str) {
        let folder = root.to_owned();
        if !files::outside(move |fs| fs.metadata(folder).is_ok_and(|found| found.is_dir())).await {
            return;
        }
        if let Err(err) = self.ensure_watcher(&WatchKey::of_root(root)).await {
            self.logf(&format!("notebook watcher: failed to watch {root}: {err}"));
        }
    }

    /// Opens the watch unless it or the one of the whole folder is open. That one takes the place of those of its files.
    async fn ensure_watcher(self: &Arc<Self>, key: &WatchKey) -> Result<(), String> {
        if self.life.ended() {
            return Ok(());
        }
        let watches = &self.desktops_files.watches;
        let opening = watches.opening.lock(key.root.clone()).await;
        let whole = WatchKey::of_root(&key.root);
        let is_watched = {
            let watchers = watches.watchers.lock().await;
            let mut open = [key, &whole]
                .into_iter()
                .filter_map(|key| watchers.get(key));
            open.any(|watcher| !watcher.ended())
        };
        if is_watched || (key.is_file() && !watches.is_asked(key)) {
            return Ok(());
        }
        let watcher = Arc::new(self.open_fs_watch(key).await?);
        let mut superseded: Vec<Arc<Watcher>> = {
            let mut watchers = watches.watchers.lock().await;
            let covered = |other: &WatchKey, watcher: &Watcher| {
                other.root == key.root && (watcher.ended() || (!key.is_file() && other.is_file()))
            };
            let superseded = watchers.extract_if(|other, watcher| covered(other, watcher));
            let superseded = superseded.map(|(_, watcher)| watcher).collect();
            watchers.insert(key.clone(), watcher.clone());
            superseded
        };
        let is_used = watches.is_asked(key)
            || (!key.is_file() && self.notebook_roots().await.contains(&key.root));
        if !is_used {
            let mut watchers = watches.watchers.lock().await;
            let ours = watchers
                .get(key)
                .is_some_and(|open| Arc::ptr_eq(open, &watcher));
            if ours {
                watchers.remove(key);
            }
            superseded.push(watcher);
        }
        drop(opening);
        for watcher in superseded {
            watcher.close().await;
        }
        Ok(())
    }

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

    /// Closes the watches that nobody needs any more, and watches the single files that a closed folder watch covered.
    pub async fn prune_root_watchers(self: &Arc<Self>) {
        let mut whole = self.notebook_roots().await;
        let watches = &self.desktops_files.watches;
        let (stale, uncovered) = {
            let mut watchers = watches.watchers.lock().await;
            let refs = watches.refs.lock();
            whole.extend(
                refs.keys()
                    .filter(|key| !key.is_file())
                    .map(|key| key.root.clone()),
            );
            let is_used = |key: &WatchKey| match key.is_file() {
                true => refs.contains_key(key) && !whole.contains(&key.root),
                false => whole.contains(&key.root),
            };
            let files = refs.keys().filter(|key| key.is_file() && is_used(key));
            let uncovered: Vec<WatchKey> = files
                .filter(|key| watchers.get(*key).is_none_or(|open| open.ended()))
                .cloned()
                .collect();
            let stale = watchers.extract_if(|key, _| !is_used(key));
            let stale: Vec<Arc<Watcher>> = stale.map(|(_, watcher)| watcher).collect();
            (stale, uncovered)
        };
        for key in uncovered {
            if let Err(err) = self.ensure_watcher(&key).await {
                self.logf(&format!(
                    "fs watcher: failed to downgrade {}/{}: {err}",
                    key.root, key.path
                ));
            }
        }
        for watcher in stale {
            watcher.close().await;
        }
    }
}
