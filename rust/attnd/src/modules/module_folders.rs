use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use attn_documents::notebook::Watcher;
use attn_foundation::command::{Caller, HandlerError};
use attn_foundation::setting::MODULES_ENABLED;
use attn_modules::modules::{self, Error, Maker, MakerKind, Problem, Taken, codes};
use attn_protocol::{ModuleFolderEvent, ModuleProblem};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::os_error;
use attn_rt::{BoxFuture, KeyedGuard, KeyedLocks, pausepoint};
use parking_lot::Mutex;

use super::module_data::ModuleKey;
use super::module_programs::is_person;
use crate::daemon::{Daemon, Features, Step};
use crate::pausepoints;

/// The home's watch on each module's folder. Whatever changes a module waits for its turn, one at a time for that module,
/// so none meets a take halfway. A module is set up once its folder's first take has ended, and no program of it runs
/// before.
#[derive(Default)]
pub struct ModuleFolders {
    turns: Arc<KeyedLocks<ModuleKey>>,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    saved: HashSet<ModuleKey>,
    set_up: HashSet<ModuleKey>,
    /// Set up, and its programs were started.
    started: HashSet<ModuleKey>,
    watches: HashMap<ModuleKey, Arc<ModuleWatch>>,
    taken: HashSet<ModuleKey>,
}

/// Holds the watched folder open, so a folder made again in its place is never the same file, and a watch left on a
/// deleted folder shows.
struct ModuleWatch {
    watcher: Watcher,
    _folder: File,
    file: (u64, u64),
}

impl ModuleWatch {
    fn is_on(&self, fs: &Fs, folder: &str) -> bool {
        let now = fs.metadata(folder);
        !self.watcher.ended() && now.is_ok_and(|now| (now.dev(), now.ino()) == self.file)
    }
}

pub type Turn = KeyedGuard<ModuleKey>;

/// A place in the queue for a module's turns, taken before the caller goes on.
pub enum Queued {
    Now(Turn),
    Behind(BoxFuture<Turn>),
}

impl Queued {
    pub async fn turn(self) -> Turn {
        match self {
            Queued::Now(turn) => turn,
            Queued::Behind(before) => {
                pausepoint::at(pausepoints::MODULE_AWAITS_TURN).await;
                before.await
            }
        }
    }
}

impl ModuleFolders {
    pub fn queue(&self, key: &ModuleKey) -> Queued {
        let (turns, key) = (self.turns.clone(), key.clone());
        let mut turn: BoxFuture<Turn> = Box::pin(async move { turns.lock(key).await });
        let first_look = Pin::new(&mut turn).poll(&mut Context::from_waker(Waker::noop()));
        match first_look {
            Poll::Ready(turn) => Queued::Now(turn),
            Poll::Pending => Queued::Behind(turn),
        }
    }

    pub fn is_set_up(&self, key: &ModuleKey) -> bool {
        self.known.lock().set_up.contains(key)
    }

    pub async fn forget(&self, which: impl Fn(&ModuleKey) -> bool) {
        let ended: Vec<Arc<ModuleWatch>> = {
            let mut known = self.known.lock();
            known.set_up.retain(|key| !which(key));
            known.started.retain(|key| !which(key));
            known.taken.retain(|key| !which(key));
            let ended = known.watches.extract_if(|key, _| which(key));
            ended.map(|(_, watch)| watch).collect()
        };
        for watch in ended {
            watch.watcher.close().await;
        }
    }
}

pub fn wire_problems(problems: &[Problem]) -> Vec<ModuleProblem> {
    let wire = |problem: &Problem| ModuleProblem {
        text: problem.text.clone(),
        file: Some(problem.file.clone()).filter(|file| !file.is_empty()),
        line: Some(problem.line).filter(|line| *line > 0),
    };
    problems.iter().map(wire).collect()
}

pub fn maker_of(caller: &Caller) -> Maker {
    match is_person(caller) {
        true => Maker {
            kind: MakerKind::Person,
            session: String::new(),
        },
        false => Maker {
            kind: MakerKind::Agent,
            session: caller.session.clone(),
        },
    }
}

impl Daemon {
    fn takes_module_folders(&self) -> bool {
        !self.life.ended() && self.role.active() && self.on(&MODULES_ENABLED)
    }

    /// Sets up every module of every profile that is not set up yet, without holding up its caller.
    pub async fn set_up_modules(self: &Arc<Self>) {
        match self.store.list_profiles(false).await {
            Ok(all) => {
                let profiles: Vec<String> = all.into_iter().map(|profile| profile.id).collect();
                self.set_up_modules_of(&profiles).await;
            }
            Err(err) => self.logf(&format!("list profiles to set up their modules: {err}")),
        }
    }

    /// Sets up modules whose shipped files may have changed, so a folder that still holds the ones before follows them.
    pub async fn set_up_again(self: &Arc<Self>, names: &[String]) {
        self.modules
            .folders
            .forget(|key| names.contains(&key.module))
            .await;
        self.set_up_modules().await;
    }

    pub async fn set_up_modules_of(self: &Arc<Self>, profiles: &[String]) {
        if !self.takes_module_folders() {
            return;
        }
        for profile in profiles {
            let of = profile.clone();
            let listed = self.modules.on_disk(move |store, fs| store.list(fs, &of));
            let listed = match listed.await {
                Ok(listed) => listed,
                Err(err) => {
                    self.logf(&format!("modules of profile {profile}: {err}"));
                    continue;
                }
            };
            for module in listed {
                let (d, key) = (self.clone(), ModuleKey::new(profile, &module.name));
                self.life
                    .go("setUpModule", async move { d.settle_module(&key).await });
            }
        }
    }

    /// Whether the home has nothing to do for a command that names the module: it took the folder and watches it now, or
    /// there is none.
    async fn module_settled(self: &Arc<Self>, key: &ModuleKey) -> bool {
        if !self.takes_module_folders() || self.modules.store.access(&key.module).is_err() {
            return true;
        }
        let (watch, taken) = {
            let known = self.modules.folders.known.lock();
            if !known.started.contains(key) {
                return false;
            }
            let watch = known.watches.get(key).cloned();
            (watch, known.taken.contains(key))
        };
        let folder = self.modules.store.folder(&key.profile, &key.module);
        let look = files::run(move |fs| match fs.metadata(&folder) {
            Err(err) if err.kind() == ErrorKind::NotFound => true,
            _ => taken && watch.is_some_and(|watch| watch.is_on(fs, &folder)),
        });
        look.await
    }

    /// Takes a folder the home does not watch, such as one copied in by hand, before it returns.
    pub async fn settle_module(self: &Arc<Self>, key: &ModuleKey) {
        if self.module_settled(key).await {
            return;
        }
        let _turn = self.modules.folders.queue(key).turn().await;
        self.settle_module_in_turn(key).await;
    }

    pub async fn settle_module_in_turn(self: &Arc<Self>, key: &ModuleKey) {
        if !self.module_settled(key).await {
            self.take_module_logged(key).await;
        }
    }

    async fn take_module_logged(self: &Arc<Self>, key: &ModuleKey) {
        let by = Maker {
            kind: MakerKind::Folder,
            session: String::new(),
        };
        let (_, result) = self.take_module(key, by).await;
        if let Err(err) = result
            && err
                .refusal()
                .is_none_or(|refusal| refusal.code != codes::NOT_FOUND)
        {
            self.logf(&format!(
                "module {} of profile {}: {err}",
                key.module, key.profile
            ));
        }
    }

    /// Takes the module's folder in the caller's turn, and has the home watch it. The watch comes first, so a save during
    /// the take is seen.
    pub async fn take_module(
        self: &Arc<Self>,
        key: &ModuleKey,
        by: Maker,
    ) -> (Taken, Result<(), Error>) {
        if let Err(err) = self.modules.store.access(&key.module) {
            return (Taken::default(), Err(err));
        }
        let folders = &self.modules.folders;
        let is_first = !folders.is_set_up(key);
        if is_first {
            let (of, now) = (key.clone(), self.clock.wall());
            let written = self
                .modules
                .on_disk(move |store, fs| store.set_up(fs, &of.profile, &of.module, now));
            if let Err(err) = written.await {
                self.logf(&format!(
                    "module {} of profile {}: writing its folder: {err}",
                    key.module, key.profile
                ));
            }
        }
        self.watch_module(key).await;
        let started = self.started_programs(key).await;
        let check = self.module_check().await;
        let (of, now) = (key.clone(), self.clock.wall());
        let take = self
            .modules
            .checking(move |store, fs| store.take(fs, &of.profile, &of.module, by, &*check, now));
        let (taken, result) = take.await;
        {
            let mut known = folders.known.lock();
            if self.takes_module_folders() {
                known.set_up.insert(key.clone());
            }
            if known.watches.contains_key(key) {
                known.taken.insert(key.clone());
            }
        }
        if taken.ran {
            self.module_version_changed(key, &started).await;
        } else if is_first {
            self.start_module_programs(key).await;
        }
        {
            let mut known = folders.known.lock();
            if known.set_up.contains(key) {
                known.started.insert(key.clone());
            }
        }
        if is_first && result.is_ok() || taken.problems_changed {
            self.to_profile_clients(&key.profile, &self.module_folder_event(key));
        }
        (taken, result)
    }

    pub fn module_folder_event(&self, key: &ModuleKey) -> ModuleFolderEvent {
        let store = &self.modules.store;
        ModuleFolderEvent {
            profile_id: key.profile.clone(),
            module: key.module.clone(),
            folder: store.folder(&key.profile, &key.module),
            problems: wire_problems(&store.problems(&key.profile, &key.module)),
            ..Default::default()
        }
    }

    async fn watch_module(self: &Arc<Self>, key: &ModuleKey) {
        let folders = &self.modules.folders;
        let path = self.modules.store.folder(&key.profile, &key.module);
        let watch = folders.known.lock().watches.get(key).cloned();
        if let Some(watch) = watch {
            let (seen, folder) = (watch.clone(), path.clone());
            if files::run(move |fs| seen.is_on(fs, &folder)).await {
                return;
            }
            {
                let mut known = folders.known.lock();
                known.watches.remove(key);
                known.taken.remove(key);
            }
            watch.watcher.close().await;
        }
        let failed = |why: String| {
            self.logf(&format!("module {}: watching {path}: {why}", key.module));
        };
        let folder = path.clone();
        let opened = files::run(move |fs| {
            let folder = fs.open(OpenOptions::new().read(true), &folder)?;
            let info = folder.metadata()?;
            Ok::<_, std::io::Error>((folder, (info.dev(), info.ino())))
        });
        let (folder, file) = match opened.await {
            Ok(opened) => opened,
            Err(err) if err.kind() == ErrorKind::NotFound => return,
            Err(err) => return failed(format!("open {path}: {}", os_error(&err))),
        };
        let (d, of) = (Arc::downgrade(self), key.clone());
        let part = |name: &str| {
            let part = modules::watched_path(name).map(str::to_owned);
            part.ok_or_else(|| "no part of the module".to_owned())
        };
        let watcher = Watcher::new(&self.life, &self.clock, &path, part, move |_| {
            if let Some(d) = d.upgrade() {
                d.module_saved(&of);
            }
            Box::pin(std::future::ready(()))
        });
        let watch = match watcher.await {
            Ok(watcher) => Arc::new(ModuleWatch {
                watcher,
                _folder: folder,
                file,
            }),
            Err(err) => return failed(err),
        };
        let is_wanted = {
            let mut known = folders.known.lock();
            let is_wanted = self.takes_module_folders();
            if is_wanted {
                known.watches.insert(key.clone(), watch.clone());
            }
            is_wanted
        };
        if !is_wanted {
            watch.watcher.close().await;
        }
    }

    /// Runs one more take of the folder after the turns taken before it. Changes that come before that take starts are part
    /// of it.
    fn module_saved(self: &Arc<Self>, key: &ModuleKey) {
        let folders = &self.modules.folders;
        if !folders.known.lock().saved.insert(key.clone()) {
            return;
        }
        let queued = folders.queue(key);
        let (d, of) = (self.clone(), key.clone());
        let has_started = self.life.go("takeSavedModule", async move {
            let _turn = queued.turn().await;
            let is_watched = {
                let mut known = d.modules.folders.known.lock();
                known.saved.remove(&of);
                known.watches.contains_key(&of)
            };
            if is_watched && d.takes_module_folders() {
                d.take_module_logged(&of).await;
            }
        });
        if !has_started {
            folders.known.lock().saved.remove(key);
        }
    }

    /// The caller's profile, once the folder of the module the caller names is taken.
    pub async fn named_module(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
    ) -> Result<String, HandlerError> {
        let profile = self.modules_profile(caller).await?;
        self.settle_module(&ModuleKey::new(&profile, module)).await;
        Ok(profile)
    }

    /// The caller's turn to change the module it names.
    pub async fn module_turn(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
    ) -> Result<(ModuleKey, Turn), HandlerError> {
        let key = self.changed_module(caller, module).await?;
        let turn = self.modules.folders.queue(&key).turn().await;
        self.changed_module(caller, module).await?;
        Ok((key, turn))
    }

    /// The module the caller may change now, or why it may not: modules may be turned off, or the home held, while the
    /// caller waits for its turn.
    async fn changed_module(
        &self,
        caller: &Caller,
        module: &str,
    ) -> Result<ModuleKey, HandlerError> {
        self.require_active_home_module()?;
        let profile = self.modules_profile(caller).await?;
        Ok(ModuleKey::new(&profile, module))
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::SetUpModules, |d, _| async move {
        d.set_up_modules().await;
        Ok(())
    });
}
