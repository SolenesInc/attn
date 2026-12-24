#[cfg_attr(target_os = "macos", path = "watcher/mac.rs")]
#[cfg_attr(not(target_os = "macos"), path = "watcher/linux.rs")]
mod system;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::{BoxFuture, CancelCtx, CancelGuard, Clock, Lifetime, Timer};
use parking_lot::Mutex;

use super::{hash, tree};
use crate::disk;
use system::{Feed, Folder};

pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(400);

pub const WATCH_DEBOUNCE_TIMER: &str = "notebook-watch-debounce";

const SELF_WRITE_TTL: Duration = Duration::from_secs(3);

/// What the system told about a path.
struct TreeEvent {
    path: String,
    is_dir: bool,
    /// Events below the path were lost.
    rescan: bool,
}

type CleanPath = Box<dyn Fn(&str) -> Result<String, String> + Send + Sync>;
type OnChange = Box<dyn Fn(Vec<String>) -> BoxFuture<()> + Send + Sync>;

/// What attn itself wrote, so that the watch does not report it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelfWrite {
    pub rel: String,
    pub hash: String,
}

struct Expected {
    until: SystemTime,
    hash: String,
}

/// Watches until it is closed or dropped, or its lifetime ends.
pub struct Watcher {
    watched: Arc<Watched>,
    ended: Arc<AtomicBool>,
    closing: CancelGuard,
    stopped: CancelCtx,
}

struct Watched {
    root: String,
    only_file: Option<String>,
    clock: Clock,
    clean_path: CleanPath,
    self_writes: Mutex<HashMap<String, Expected>>,
}

impl Watcher {
    /// Tells `on_change` the paths below the root that changed. It is called once at a time.
    pub async fn new(
        life: &Lifetime,
        clock: &Clock,
        root: &str,
        clean_path: impl Fn(&str) -> Result<String, String> + Send + Sync + 'static,
        on_change: impl Fn(Vec<String>) -> BoxFuture<()> + Send + Sync + 'static,
    ) -> Result<Watcher, String> {
        let watched = Watched {
            root: filepath::clean(root),
            only_file: None,
            clock: clock.clone(),
            clean_path: Box::new(clean_path),
            self_writes: Mutex::default(),
        };
        Watcher::start(life, watched, Box::new(on_change)).await
    }

    pub async fn new_for_file(
        life: &Lifetime,
        clock: &Clock,
        path: &str,
        on_change: impl Fn(Vec<String>) -> BoxFuture<()> + Send + Sync + 'static,
    ) -> Result<Watcher, String> {
        let clean = filepath::clean(path);
        let name = filepath::base(&clean).to_owned();
        if matches!(name.as_str(), "." | "/") {
            return Err(format!(
                "notebook watcher: invalid file path {}",
                attn_rt::golang::quote(path)
            ));
        }
        let only = name.clone();
        let watched = Watched {
            root: filepath::dir(&clean),
            only_file: Some(name),
            clock: clock.clone(),
            clean_path: Box::new(move |rel| match rel == only {
                true => Ok(only.clone()),
                false => Err("invalid argument".to_owned()),
            }),
            self_writes: Mutex::default(),
        };
        Watcher::start(life, watched, Box::new(on_change)).await
    }

    async fn start(
        life: &Lifetime,
        watched: Watched,
        on_change: OnChange,
    ) -> Result<Watcher, String> {
        let watched = Arc::new(watched);
        let opening = watched.clone();
        let (feed, folder) = files::outside(move |fs| opening.open(fs)).await?;
        let feed = Feed::new(feed).map_err(|err| format!("notebook watcher: {err}"))?;
        let (closing, close) = life.ctx().with_cancel();
        let (stopped, stop) = CancelCtx::background().with_cancel();
        let ended = Arc::new(AtomicBool::new(false));
        let watching = Watching {
            watched: watched.clone(),
            on_change,
            closing,
            ended: ended.clone(),
        };
        let is_started = life.go("notebook watcher", async move {
            watching.run(feed, folder).await;
            drop(stop);
        });
        if !is_started {
            return Err("notebook watcher: the daemon is stopping".to_owned());
        }
        Ok(Watcher {
            watched,
            ended,
            closing: close,
            stopped,
        })
    }

    /// Runs the writes while no change is judged, and does not report what they say they wrote.
    pub fn mutate(&self, fs: &Fs, write: impl FnOnce(&Fs) -> Vec<SelfWrite>) {
        let mut self_writes = self.watched.self_writes.lock();
        let written = write(fs);
        let until = self.watched.clock.now() + SELF_WRITE_TTL;
        for SelfWrite { rel, hash } in written {
            if let Ok(path) = (self.watched.clean_path)(&rel) {
                self_writes.insert(path, Expected { until, hash });
            }
        }
    }

    /// Returns once nothing more is reported.
    pub async fn close(&self) {
        self.closing.cancel();
        self.stopped.done().await;
    }

    /// Whether the watch ended by itself, as it does when its folder is moved or deleted. It reports "." once then, and
    /// nothing after.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }
}

struct Watching {
    watched: Arc<Watched>,
    on_change: OnChange,
    closing: CancelCtx,
    ended: Arc<AtomicBool>,
}

impl Watching {
    async fn run(self, mut feed: Feed, folder: Folder) {
        self.report(&mut feed, folder).await;
        files::drop_outside(feed);
    }

    async fn report(&self, feed: &mut Feed, mut folder: Folder) {
        let mut pending = BTreeSet::new();
        let mut debounce: Option<Timer> = None;
        loop {
            let debounced = async {
                match &mut debounce {
                    Some(timer) => timer.fired().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                _ = self.closing.done() => return,
                _ = debounced => {
                    debounce = None;
                    let (watched, changed) = (self.watched.clone(), std::mem::take(&mut pending));
                    let judge = files::outside(move |fs| watched.without_self_writes(fs, changed));
                    let Ok(changed) = self.closing.wait(judge).await else {
                        return;
                    };
                    if !changed.is_empty() {
                        (self.on_change)(changed).await;
                    }
                }
                told = feed.next() => {
                    let Some(told) = told else {
                        return self.ended_by_itself().await;
                    };
                    let watched = self.watched.clone();
                    let look = files::outside(move |fs| {
                        let (events, is_over) = folder.changes(fs, told);
                        let mut found = BTreeSet::new();
                        for event in events {
                            watched.find_changed(fs, event, &mut found);
                        }
                        (folder, found, is_over)
                    });
                    let Ok((looked, found, is_over)) = self.closing.wait(look).await else {
                        return;
                    };
                    folder = looked;
                    if is_over {
                        return self.ended_by_itself().await;
                    }
                    pending.extend(found);
                    if !pending.is_empty() && debounce.is_none() {
                        let clock = &self.watched.clock;
                        debounce = Some(clock.new_timer(WATCH_DEBOUNCE_TIMER, WATCH_DEBOUNCE));
                    }
                }
            }
        }
    }

    async fn ended_by_itself(&self) {
        if self.closing.err().is_none() {
            self.ended.store(true, Ordering::Release);
            (self.on_change)(vec![".".to_owned()]).await;
        }
    }
}

impl Watched {
    fn open(&self, fs: &Fs) -> Result<(system::Opened, Folder), String> {
        let info = disk::stat(fs, &self.root).map_err(|err| format!("notebook watcher: {err}"))?;
        if !info.is_dir() {
            return Err(format!(
                "notebook watcher: {} is not a directory",
                self.root
            ));
        }
        match &self.only_file {
            None => system::open_tree(fs, &self.root),
            Some(name) => system::open_file(fs, &filepath::join(&[&self.root, name])),
        }
    }

    fn find_changed(&self, fs: &Fs, event: TreeEvent, found: &mut BTreeSet<String>) {
        if let Some(only) = &self.only_file {
            let is_only = || filepath::rel(&self.root, &event.path).is_ok_and(|rel| rel == *only);
            if event.rescan || is_only() {
                found.insert(only.clone());
            }
            return;
        }
        let Some(rel) = self.visible(&event.path) else {
            return;
        };
        if event.is_dir || event.rescan {
            let _ = tree::walk(fs, &event.path, &mut |seen| {
                if !seen.is_dir {
                    found.extend(self.trackable(seen.path));
                }
            });
            if event.rescan && rel == "." {
                found.insert(rel);
            }
        }
        found.extend(self.trackable(&event.path));
    }

    fn without_self_writes(&self, fs: &Fs, changed: BTreeSet<String>) -> Vec<String> {
        let mut self_writes = self.self_writes.lock();
        let now = self.clock.now();
        self_writes.retain(|_, expected| now <= expected.until);
        let is_other = |rel: &String| {
            let Some(expected) = self_writes.get(rel) else {
                return true;
            };
            let content = disk::read(fs, &filepath::join(&[&self.root, rel]));
            content.map_or(String::new(), |content| hash(&content)) != expected.hash
        };
        changed.into_iter().filter(is_other).collect()
    }

    /// The path from the root, when neither it nor a folder above it is hidden.
    fn visible(&self, path: &str) -> Option<String> {
        let rel = filepath::rel(&self.root, path).ok()?;
        let hides = |part: &str| part.starts_with('.') && part != ".luaurc";
        (rel == "." || !rel.split('/').any(hides)).then_some(rel)
    }

    fn trackable(&self, path: &str) -> Option<String> {
        (self.clean_path)(&self.visible(path)?).ok()
    }
}
