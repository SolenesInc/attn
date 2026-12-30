//! Keeps the Notebook folders of the home and its outposts the same. The engine that does the copying is a program of its
//! own, in `sync_engine`; what is copied, with whom, and what the user hears of it is decided here.

pub(crate) mod changeover;
pub(crate) mod conflicts;
pub(crate) mod copies;
pub(crate) mod folder_list;
pub(crate) mod moves;
pub(crate) mod progress;
pub(crate) mod state;
pub(crate) mod streams;

use std::collections::{BTreeMap, HashMap};
use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::{config, setting};
use attn_network::enrollment::Status;
use attn_rt::bus::Event;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, golang};
use tokio::sync::{Notify, oneshot};

use crate::attnsync;
use crate::notebook_sync::changeover::before_attnsync;
use crate::prelude::*;
use crate::sync_engine::{EngineConfig, FolderSpec, Shared};
use attnd_base::daemon::facts::{OUTPOST_CHANGED, SETTING_CHANGED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::documents::notebook_folders::NotebookFolder;
use attnd_state::documents::notebook_sync::state::{FolderState, NotebookState};
use attnd_state::documents::notebook_sync::{Folders, ForMove, Known, NotebookSync, Run};
use attnd_state::documents::sync_engine::{FolderStatus, Stands, Statuses, SyncEngine};

const TRASH_DAYS: u32 = 30;

const REPORT_EVERY: Duration = Duration::from_millis(500);

const RESCAN_EVERY: Duration = Duration::from_hours(1);

const RESTART_TIMER: &str = "notebook-sync-restart";

const FIRST_RESTART: Duration = Duration::from_secs(2);

const LONGEST_RESTART: Duration = Duration::from_secs(5 * 60);

#[methods]
impl Run {
    fn status(&self, folder: &str, peer: &str) -> FolderStatus {
        let status = self.statuses.get(&(folder.to_owned(), peer.to_owned()));
        status.cloned().unwrap_or_default()
    }
}

#[methods]
impl Known {
    fn state_of(&self, home: &str) -> Option<&NotebookState> {
        self.state.as_ref().filter(|state| state.home == home)
    }

    fn folder(&self, id: &str) -> Option<&FolderState> {
        self.state.as_ref()?.folder(id)
    }

    fn run_of(&mut self, engine: &Arc<SyncEngine>) -> Option<&mut Run> {
        self.run
            .as_mut()
            .filter(|run| Arc::ptr_eq(&run.engine, engine))
    }
}

#[methods]
impl NotebookSync {
    pub fn tell_changed(&self) {
        self.changed.send_replace(());
    }

    fn engine(&self) -> Option<Arc<SyncEngine>> {
        self.known.lock().run.as_ref().map(|run| run.engine.clone())
    }
}

/// What this machine should sync now.
pub struct Wanted {
    home: String,
    is_home: bool,
    peers: Vec<String>,
    listed: Vec<NotebookFolder>,
}

/// The engine, the folders that it syncs, and why the others cannot sync.
type Synced = (Arc<SyncEngine>, Folders, Folders);

#[derive(Default)]
struct FolderStates {
    prepared: Folders,
    unprepared: BTreeMap<String, FolderState>,
    leaving: Folders,
}

pub fn register(f: &mut Features) {
    f.step(Step::ConfigureNotebookSync, |d, _| async move {
        d.configure_notebook_sync().await;
        Ok(())
    });
    folder_list::register(f);
    streams::register(f);
}

/// A duration that a test sets, or the usual one.
fn harness_duration(name: &str, usual: Duration) -> Duration {
    if config::env("ATTN_HARNESS_DATA_DIR").is_empty() {
        return usual;
    }
    let asked = golang::parse_duration(&config::env(name));
    asked.filter(|asked| !asked.is_zero()).unwrap_or(usual)
}

/// Whether attnsync does the syncing. Only a test can choose the Go engine.
fn uses_attnsync() -> bool {
    config::env("ATTN_HARNESS_DATA_DIR").is_empty()
        || config::env("ATTN_HARNESS_NOTEBOOK_ENGINE") != "go"
}

fn report_every() -> Duration {
    harness_duration("ATTN_HARNESS_NOTEBOOK_PROGRESS_INTERVAL", REPORT_EVERY)
}

fn rescan_every() -> Duration {
    harness_duration("ATTN_HARNESS_NOTEBOOK_RESCAN_INTERVAL", RESCAN_EVERY)
}

fn watch_delay_seconds() -> f64 {
    const SHORTEST: Duration = Duration::from_millis(10);
    let asked = harness_duration("ATTN_HARNESS_NOTEBOOK_WATCH_DELAY", Duration::ZERO);
    match asked.is_zero() {
        true => 0.0,
        false => asked.max(SHORTEST).as_secs_f64(),
    }
}

fn shared(peers: &[String], folders: &Folders, paused: &Folders) -> Shared {
    let spec = |paused| {
        move |(id, root): (&String, &String)| FolderSpec {
            id: id.clone(),
            root: root.clone(),
            paused,
        }
    };
    Shared {
        peers: peers.to_vec(),
        folders: (folders.iter().map(spec(false)))
            .chain(paused.iter().map(spec(true)))
            .collect(),
    }
}

/// Takes the folders of the home into the state. One that no profile uses any more leaves the sync.
fn list_home_folders(state: &mut NotebookState, listed: &[NotebookFolder], epoch: &str) {
    let folders = state.folders_mut();
    for entry in folders.values_mut() {
        entry.profiles.clear();
    }
    for folder in listed {
        let entry = folders
            .entry(folder.id.clone())
            .or_insert_with(|| FolderState {
                root: folder.home_path.clone(),
                epoch: epoch.into(),
                ..FolderState::default()
            });
        entry.profiles = folder.profiles.clone();
    }
}

fn unix_nanos(at: SystemTime) -> u128 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[methods]
impl Daemon {
    fn notebook_home(&self, status: &Status) -> String {
        match status.is_home() {
            true => status.home_id.clone(),
            false => status.copied_from().into(),
        }
    }

    async fn notebook_home_device(&self, status: &Status) -> String {
        if status.awaits_home_id() {
            return status.home_daemon_id.clone();
        }
        if let Some(conn) = self.home_bridge() {
            return conn.peer().daemon_id.clone();
        }
        let kept = self.kept_notebook_state().await.ok().flatten();
        kept.map(|kept| kept.home_device).unwrap_or_default()
    }

    /// None when there is no machine to sync with.
    async fn wanted_notebook_sync(&self) -> Result<Option<Wanted>, String> {
        if self.notebook_sync().known.lock().for_move == ForMove::Closed {
            return Ok(None);
        }
        let status = self.enrollment_status();
        let (home, is_home) = (self.notebook_home(&status), status.is_home());
        let (mut peers, mut listed) = (Vec::new(), Vec::new());
        if is_home {
            if !self.role.active() {
                return Ok(None);
            }
            let rows = self
                .store
                .list_outposts()
                .await
                .map_err(|err| err.to_string())?;
            peers.extend(
                rows.into_iter()
                    .map(|row| row.daemon_id)
                    .filter(|id| !id.is_empty()),
            );
            peers.sort();
            listed = self.notebook_folders().await?;
        } else {
            let device = self.notebook_home_device(&status).await;
            if !home.is_empty() && !device.is_empty() {
                peers.push(device);
            }
        }
        Ok((!peers.is_empty()).then_some(Wanted {
            home,
            is_home,
            peers,
            listed,
        }))
    }

    /// Syncs the Notebook with the machines that this one is paired with now.
    pub async fn configure_notebook_sync(self: &Arc<Self>) {
        let (d, (tell, done)) = (self.clone(), oneshot::channel());
        let started = self.life.go("configureNotebookSync", async move {
            d.configure_notebook_sync_now().await;
            let _ = tell.send(());
        });
        if started {
            let _ = done.await;
        }
    }

    async fn configure_notebook_sync_now(self: &Arc<Self>) {
        let sync = self.notebook_sync();
        let _configuring = sync.configuring.lock().await;
        if sync.known.lock().for_move == ForMove::GoesOn {
            return;
        }
        let waiting = sync.known.lock().restart.take();
        drop(waiting);
        let applied = self.apply_notebook_sync().await;
        {
            let mut known = sync.known.lock();
            match &applied {
                Err(err) => known.error = err.clone(),
                Ok(None) => known.error.clear(),
                Ok(Some(engine)) => {
                    if let Some(run) = known.run_of(engine) {
                        run.refresh.notify_one();
                        known.error.clear();
                    }
                }
            }
        }
        sync.tell_changed();
        if let Err(err) = applied {
            self.logf(&format!("Notebook sync: {err}"));
            self.restart_notebook_sync_later();
        }
        self.refresh_notebook_rows().await;
        self.publish_notebook_sync_settings().await;
    }

    async fn apply_notebook_sync(self: &Arc<Self>) -> Result<Option<Arc<SyncEngine>>, String> {
        let sync = self.notebook_sync();
        let wanted = self.wanted_notebook_sync().await;
        let running = {
            let known = sync.known.lock();
            known
                .run
                .as_ref()
                .map(|run| (run.engine.clone(), run.home.clone()))
        };
        let mut engine = None;
        if let Some((running, home)) = running {
            let fits = |wanted: &Wanted| wanted.home == home && running.ctx().err().is_none();
            if matches!(&wanted, Ok(Some(wanted)) if fits(wanted)) {
                engine = Some(running);
            } else {
                self.stop_notebook_engine(&running).await;
            }
        }
        let Some(wanted) = wanted?.filter(|_| !self.life.ended()) else {
            return Ok(None);
        };
        self.load_notebook_state(&wanted.home).await?;
        if uses_attnsync() {
            self.change_over_from_go(wanted.is_home).await?;
        }
        self.take_in_notebook_folders(&wanted).await?;
        let states = self.notebook_folder_states();
        let syncs = match uses_attnsync() {
            true => self.sync_with_attnsync(engine, &wanted, &states).await?,
            false => self.sync_with_go(engine, &wanted, &states).await?,
        };
        let Some((engine, ready, failed)) = syncs else {
            return Ok(None);
        };
        if let Some(run) = sync.known.lock().run_of(&engine) {
            run.conflicts.retain(|id, _| ready.contains_key(id));
            run.statuses.retain(|(id, _), _| ready.contains_key(id));
            run.failed = failed;
        }
        let leaving = states.leaving;
        if !leaving.is_empty() {
            let leave = move |_: &Known, state: &mut NotebookState| {
                let folders = state.folders_mut();
                folders.retain(|id, entry| !leaving.contains_key(id) || !entry.profiles.is_empty());
                Ok(())
            };
            self.change_notebook_state(leave).await?;
        }
        for root in ready.values() {
            self.ensure_notebook_watcher(root).await;
        }
        Ok(Some(engine))
    }

    async fn sync_with_go(
        self: &Arc<Self>,
        running: Option<Arc<SyncEngine>>,
        wanted: &Wanted,
        states: &FolderStates,
    ) -> Result<Option<Synced>, String> {
        let peers = &wanted.peers;
        let engine = match running {
            None => match self.start_go(wanted, states).await? {
                Some(engine) => engine,
                None => return Ok(None),
            },
            Some(engine) => engine,
        };
        if !states.unprepared.is_empty() || !states.leaving.is_empty() {
            self.sync_these_folders(&engine, peers, &states.prepared)
                .await?;
        }
        let (ready, failed) = self.prepare_notebook_folders(states).await;
        let changed = {
            let mut known = self.notebook_sync().known.lock();
            known
                .run_of(&engine)
                .is_some_and(|run| run.peers != *peers || run.folders != ready)
        };
        if changed {
            self.sync_these_folders(&engine, peers, &ready).await?;
        }
        Ok(Some((engine, ready, failed)))
    }

    /// The engine works with the same folders until it ends, so other folders need another engine.
    async fn sync_with_attnsync(
        self: &Arc<Self>,
        running: Option<Arc<SyncEngine>>,
        wanted: &Wanted,
        states: &FolderStates,
    ) -> Result<Option<Synced>, String> {
        let mut running = running;
        let is_to_prepare = |engine: &Arc<SyncEngine>| {
            let has = engine.attnsync().map(|of| &of.folders);
            has.is_some_and(|has| states.unprepared.keys().any(|id| has.contains_key(id)))
        };
        if let Some(engine) = running.take_if(|engine| is_to_prepare(engine)) {
            self.stop_notebook_engine(&engine).await;
        }
        let (ready, failed) = self.prepare_notebook_folders(states).await;
        let folders = self.attnsync_folders(wanted, &ready);
        let fits = |engine: &mut Arc<SyncEngine>| {
            let of = engine.attnsync();
            of.is_some_and(|of| attnsync::are_the_same(&of.folders, &folders))
        };
        if let Some(engine) = running.take_if(|engine| !fits(engine)) {
            self.stop_notebook_engine(&engine).await;
        }
        if !states.leaving.is_empty() {
            self.forget_attnsync_tables(&states.leaving).await?;
        }
        if let Some(engine) = running {
            engine.set_peers(&wanted.peers);
            if let Some(run) = self.notebook_sync().known.lock().run_of(&engine) {
                run.peers.clone_from(&wanted.peers);
            }
            return Ok(Some((engine, ready, failed)));
        }
        let config = self.attnsync_config(wanted, folders);
        let opened = SyncEngine::open_attnsync(&self.life, config).await?;
        let Some(engine) = opened else {
            return Ok(None);
        };
        let parent = self.life.ctx().clone();
        let follows = self.follow_engine(parent, engine, wanted, &ready).await;
        Ok(follows.map(|engine| (engine, ready, failed)))
    }

    fn attnsync_config(
        &self,
        wanted: &Wanted,
        folders: BTreeMap<String, attnsync_engine::FolderSpec>,
    ) -> attnsync::Config {
        let root = self.data_root.to_string_lossy();
        attnsync::Config {
            tables: self.attnsync_dir(),
            trash: filepath::join(&[&root, "notebook-trash"]),
            device: self.daemon_instance_id.clone(),
            report_every: report_every(),
            folders,
            peers: wanted.peers.clone(),
        }
    }

    fn attnsync_folders(
        &self,
        wanted: &Wanted,
        ready: &Folders,
    ) -> BTreeMap<String, attnsync_engine::FolderSpec> {
        let known = self.notebook_sync().known.lock();
        let home = (!wanted.is_home).then(|| wanted.peers[0].as_str());
        let index = self.go_index_dir();
        let spec = |(id, root): (&String, &String)| {
            let entry = known.folder(id)?;
            let before = before_attnsync(entry, wanted.is_home, &self.daemon_instance_id, &index);
            let spec = attnsync::folder(id, &entry.epoch, root, home, before, rescan_every());
            Some((id.clone(), spec))
        };
        ready.iter().filter_map(spec).collect()
    }

    /// What ends the sync with these machines.
    fn notebook_sync_parent(&self, wanted: &Wanted) -> Option<CancelCtx> {
        match wanted.is_home {
            true => self.role.context(),
            false => Some(self.life.ctx().clone()),
        }
    }

    async fn sync_these_folders(
        &self,
        engine: &Arc<SyncEngine>,
        peers: &[String],
        folders: &Folders,
    ) -> Result<(), String> {
        engine
            .set_folders(shared(peers, folders, &Folders::new()))
            .await?;
        if let Some(run) = self.notebook_sync().known.lock().run_of(engine) {
            (run.peers, run.folders) = (peers.to_vec(), folders.clone());
        }
        Ok(())
    }

    /// Keeps which folders the home has, or at an outpost which daemon its home is.
    async fn take_in_notebook_folders(&self, wanted: &Wanted) -> Result<(), String> {
        if !wanted.is_home {
            let device = wanted.peers[0].clone();
            let change = move |_: &Known, state: &mut NotebookState| {
                state.home_device = device;
                Ok(())
            };
            return self.change_notebook_state(change).await;
        }
        let (epoch, listed) = (
            unix_nanos(self.clock.wall()).to_string(),
            wanted.listed.clone(),
        );
        let change = move |_: &Known, state: &mut NotebookState| {
            list_home_folders(state, &listed, &epoch);
            Ok(())
        };
        self.change_notebook_state(change).await?;
        self.set_home_notebook_folders(&wanted.listed);
        Ok(())
    }

    fn notebook_folder_states(&self) -> FolderStates {
        let known = self.notebook_sync().known.lock();
        let mut states = FolderStates::default();
        for (id, entry) in known.state.iter().flat_map(NotebookState::folders) {
            let (id, root) = (id.clone(), entry.root.clone());
            if entry.profiles.is_empty() {
                states.leaving.insert(id, root);
            } else if entry.initialized {
                states.prepared.insert(id, root);
            } else {
                states.unprepared.insert(id, entry.clone());
            }
        }
        states
    }

    /// The folders that can sync, and why the others cannot.
    async fn prepare_notebook_folders(&self, states: &FolderStates) -> (Folders, Folders) {
        let (mut ready, mut failed) = (states.prepared.clone(), Folders::new());
        for (id, entry) in &states.unprepared {
            match self.prepare_notebook_folder(id, entry).await {
                Ok(()) => {
                    ready.insert(id.clone(), entry.root.clone());
                }
                Err(err) => {
                    self.logf(&format!("Notebook sync: prepare {}: {err}", entry.root));
                    failed.insert(id.clone(), err);
                }
            }
        }
        (ready, failed)
    }

    async fn start_go(
        self: &Arc<Self>,
        wanted: &Wanted,
        states: &FolderStates,
    ) -> Result<Option<Arc<SyncEngine>>, String> {
        let Some(parent) = self.notebook_sync_parent(wanted) else {
            return Ok(None);
        };
        let mut unindexed = states.leaving.clone();
        let unprepared = states.unprepared.iter();
        unindexed.extend(unprepared.map(|(id, entry)| (id.clone(), entry.root.clone())));
        let root = self.data_root.to_string_lossy().into_owned();
        let config = EngineConfig {
            index: self.go_index_dir(),
            device: self.daemon_instance_id.clone(),
            trash: filepath::join(&[&root, "notebook-trash"]),
            trash_days: TRASH_DAYS,
            report_every_ms: report_every().as_millis().try_into().unwrap_or(u64::MAX),
            watch_delay_s: watch_delay_seconds(),
            rescan_every_s: rescan_every().as_secs().max(1),
            shared: shared(&wanted.peers, &states.prepared, &unindexed),
        };
        let d = Arc::downgrade(self);
        let logf = move |line: &str| {
            if let Some(d) = d.upgrade() {
                d.logf(line);
            }
        };
        let lock = self.pid_file.as_fd();
        let opened = SyncEngine::open(&self.life, &parent, logf, &root, lock, &config).await?;
        let Some(engine) = opened else {
            return Ok(None);
        };
        Ok(self
            .follow_engine(parent, engine, wanted, &states.prepared)
            .await)
    }

    /// Takes in what the new engine says from now on. None when the daemon ends.
    async fn follow_engine(
        self: &Arc<Self>,
        parent: CancelCtx,
        engine: Arc<SyncEngine>,
        wanted: &Wanted,
        folders: &Folders,
    ) -> Option<Arc<SyncEngine>> {
        let refresh = Arc::new(Notify::new());
        self.notebook_sync().known.lock().run = Some(Run {
            engine: engine.clone(),
            refresh: refresh.clone(),
            home: wanted.home.clone(),
            is_home: wanted.is_home,
            peers: wanted.peers.clone(),
            folders: folders.clone(),
            failed: Folders::new(),
            streams: HashMap::new(),
            opened: 0,
            reports: HashMap::new(),
            conflicts: BTreeMap::new(),
            statuses: Statuses::new(),
        });
        let (d, followed) = (self.clone(), engine.clone());
        let follows = self.life.go("notebookSync", async move {
            d.follow_notebook_engine(&parent, &followed, &refresh).await;
        });
        if !follows {
            self.stop_notebook_engine(&engine).await;
            return None;
        }
        Some(engine)
    }

    /// Lets the engine end, and returns once nothing of it runs any more.
    async fn stop_notebook_engine(&self, engine: &Arc<SyncEngine>) {
        engine.stop().await;
        self.forget_notebook_engine(engine);
    }

    fn forget_notebook_engine(&self, engine: &Arc<SyncEngine>) {
        let sync = self.notebook_sync();
        let mut known = sync.known.lock();
        if known.run_of(engine).is_some() {
            known.run = None;
            sync.tell_changed();
        }
    }

    /// Takes in what the engine says until it ends or `parent` does. An engine that ends by itself starts again.
    async fn follow_notebook_engine(
        self: &Arc<Self>,
        parent: &CancelCtx,
        engine: &Arc<SyncEngine>,
        refresh: &Notify,
    ) {
        if engine.attnsync().is_none() {
            self.refresh_notebook_conflicts(engine).await;
        }
        loop {
            tokio::select! {
                _ = parent.done() => break engine.stop().await,
                () = refresh.notified(), if engine.attnsync().is_none() => {
                    self.refresh_notebook_conflicts(engine).await
                }
                news = engine.news() => {
                    let Some(news) = news else {
                        break engine.gone().await;
                    };
                    if news.missed {
                        self.logf("Notebook sync event overflow; refreshing conflicts and health");
                        self.refresh_notebook_conflicts(engine).await;
                    } else {
                        for (folder, paths) in &news.conflicts {
                            self.update_notebook_conflicts(engine, folder, paths).await;
                        }
                    }
                    if let Some(statuses) = news.status {
                        self.tell_of_engine_faults(&statuses).await;
                        self.notebook_status_changed(engine, statuses);
                        self.end_go_era(engine).await;
                    }
                }
            }
            self.refresh_notebook_rows().await;
            self.publish_notebook_sync_settings().await;
        }
        let failure = engine.failure();
        if let Some(failure) = &failure {
            let mut known = self.notebook_sync().known.lock();
            if known.run_of(engine).is_some() {
                known.error = format!("sync engine stopped: {failure}");
            }
        }
        if failure.is_some() {
            self.tell_of_engine_panic(engine).await;
        }
        self.forget_notebook_engine(engine);
        if let Some(failure) = failure {
            self.logf(&format!("Notebook sync: {failure}"));
            self.restart_notebook_sync_later();
        }
        self.refresh_notebook_rows().await;
        self.publish_notebook_sync_settings().await;
    }

    fn notebook_status_changed(&self, engine: &Arc<SyncEngine>, statuses: Statuses) {
        let sync = self.notebook_sync();
        let mut known = sync.known.lock();
        let Some(run) = known.run_of(engine) else {
            return;
        };
        run.statuses = statuses;
        let scanned = |id: &String| {
            let mut peers = run.peers.iter();
            peers.any(|peer| run.status(id, peer).scan_complete)
        };
        if run.folders.keys().any(scanned) {
            known.restart_after = None;
        }
        sync.tell_changed();
    }

    /// Each fault goes to the log and to the maintainers once.
    async fn tell_of_engine_faults(&self, statuses: &Statuses) {
        for ((folder, _), status) in statuses {
            for fault in &status.faults {
                if !self.is_untold_fault(folder, fault.kind) {
                    continue;
                }
                self.logf(&format!("Notebook sync: folder {folder}: {}", fault.what));
                if fault.kind != attnsync::INDEX_UNREAD {
                    let text = format!("Notebook sync: {}", fault.what);
                    self.vent_own_fault(&self.profile_of_folder(folder), &text)
                        .await;
                }
            }
        }
    }

    /// Tells the maintainers the line of code and not the text of the panic, which can name a file.
    async fn tell_of_engine_panic(&self, engine: &Arc<SyncEngine>) {
        let Some((of, panicked)) = engine.attnsync().zip(attnsync::panicked()) else {
            return;
        };
        let Some(folder) = of.folders.keys().next() else {
            return;
        };
        if self.is_untold_fault("", &panicked.at) {
            let text = format!("Notebook sync: the engine panicked at {}", panicked.at);
            self.vent_own_fault(&self.profile_of_folder(folder), &text)
                .await;
        }
    }

    fn is_untold_fault(&self, folder: &str, kind: &str) -> bool {
        let mut known = self.notebook_sync().known.lock();
        known.told.insert((folder.into(), kind.into()))
    }

    fn profile_of_folder(&self, folder: &str) -> String {
        let known = self.notebook_sync().known.lock();
        let entry = known.folder(folder);
        let profile = entry.and_then(|entry| entry.profiles.first());
        profile.cloned().unwrap_or_default()
    }

    async fn end_go_era(&self, engine: &Arc<SyncEngine>) {
        let in_sync: Vec<String> = {
            let mut known = self.notebook_sync().known.lock();
            let after_go = known.state.iter().flat_map(NotebookState::folders);
            let after_go = after_go.filter(|(_, entry)| !entry.go_home.is_empty());
            let after_go: Vec<String> = after_go.map(|(id, _)| id.clone()).collect();
            let Some(run) = known.run_of(engine) else {
                return;
            };
            let is_in_sync = |id: &String| {
                let mut peers = run.peers.iter();
                peers.any(|peer| run.status(id, peer).stands == Some(Stands::InSync))
            };
            after_go.into_iter().filter(is_in_sync).collect()
        };
        if !in_sync.is_empty()
            && let Err(err) = self.forget_go_home(in_sync).await
        {
            self.logf(&format!("Notebook sync: {err}"));
        }
    }

    /// Tries again after a pause, which doubles until a folder has been scanned.
    fn restart_notebook_sync_later(self: &Arc<Self>) {
        let mut known = self.notebook_sync().known.lock();
        if known.restart.is_some() {
            return;
        }
        let after = known.restart_after.unwrap_or(FIRST_RESTART);
        known.restart_after = Some((after * 2).min(LONGEST_RESTART));
        let d = self.clone();
        let restart = move || -> attn_rt::BoxFuture<()> {
            Box::pin(async move { d.configure_notebook_sync().await })
        };
        known.restart = Some(
            self.life
                .after_func(&self.clock, RESTART_TIMER, after, restart),
        );
    }

    pub(super) async fn publish_notebook_sync_settings(&self) {
        let shown = self.notebook_sync_settings();
        let before = std::mem::replace(&mut self.notebook_sync().known.lock().shown, shown.clone());
        let mut facts = Vec::new();
        if before.0 != shown.0 {
            facts.push(Event::new(
                SETTING_CHANGED,
                &setting::NOTEBOOK_SYNC_STATE.key,
            ));
        }
        if before.1 != shown.1 {
            facts.push(Event::new(
                SETTING_CHANGED,
                &setting::NOTEBOOK_SYNC_LAST_ERROR.key,
            ));
        }
        if !facts.is_empty() {
            #[expect(
                clippy::disallowed_methods,
                reason = "the state of the sync is kept in memory"
            )]
            self.publish_facts(facts).await;
        }
    }

    /// Keys what is kept for a home on the id that it has now.
    pub async fn adopt_notebook_sync_home(&self, from: &str, to: &str) -> Result<bool, String> {
        let sync = self.notebook_sync();
        let _configuring = sync.configuring.lock().await;
        let kept = self.kept_notebook_state().await?;
        if kept.is_none_or(|kept| kept.home != from) {
            return Ok(false);
        }
        self.load_notebook_state(from).await?;
        if let Some(run) = &mut sync.known.lock().run
            && run.home == from
        {
            run.home = to.into();
        }
        let is_other = from != self.daemon_instance_id;
        let (from, to) = (from.to_owned(), to.to_owned());
        let adopt = move |_: &Known, state: &mut NotebookState| {
            state.home = to;
            if is_other && state.home_device.is_empty() {
                state.home_device = from;
            }
            Ok(())
        };
        self.change_notebook_state(adopt).await?;
        Ok(true)
    }

    /// Stops the sync with another home, and forgets what was kept for it.
    pub async fn drop_notebook_sync_from_other_home(&self) -> Result<(), String> {
        let sync = self.notebook_sync();
        let home = self.notebook_home(&self.enrollment_status());
        let _configuring = sync.configuring.lock().await;
        let other = {
            let known = sync.known.lock();
            let run = known.run.as_ref().filter(|run| run.home != home);
            run.map(|run| run.engine.clone())
        };
        if let Some(engine) = other {
            self.stop_notebook_engine(&engine).await;
        }
        self.load_notebook_state(&home).await
    }

    pub async fn forget_notebook_sync_peer(&self, peer: &str) {
        let sync = self.notebook_sync();
        let _configuring = sync.configuring.lock().await;
        let runs = {
            let mut known = sync.known.lock();
            known.rejections.remove(peer);
            known.taken.remove(peer);
            if let Some(run) = &mut known.run {
                run.reports.remove(peer);
                run.streams.remove(peer);
            }
            known.run.is_some()
        };
        if runs {
            let peer = peer.to_owned();
            let forget = move |_: &Known, state: &mut NotebookState| {
                for entry in state.folders_mut().values_mut() {
                    entry.completed.remove(&peer);
                    entry.copies.remove(&peer);
                }
                Ok(())
            };
            if let Err(err) = self.change_notebook_state(forget).await {
                self.logf(&format!("forget Notebook peer: {err}"));
            }
            return;
        }
        if self
            .store
            .list_outposts()
            .await
            .is_ok_and(|rows| rows.is_empty())
            && let Err(err) = self.remove_notebook_state().await
        {
            self.logf(&format!("remove Notebook sync index: {err}"));
        }
    }

    pub(super) async fn tell_of_outposts(&self, changed: Vec<String>) {
        if !changed.is_empty() {
            let facts = changed.iter().map(|id| Event::new(OUTPOST_CHANGED, id));
            #[expect(
                clippy::disallowed_methods,
                reason = "the progress of a sync is kept in memory"
            )]
            self.publish_facts(facts.collect()).await;
        }
    }
}
