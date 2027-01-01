use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_foundation::setting::{self, Class};
use attn_protocol::SessionID;
use attn_rt::bus::{Event, Logf};
use attn_rt::db::{self, Connections, Opening};
use attn_rt::docstore::{self, DocStore};
use attn_rt::files::{self, Fs};
use attn_rt::{Clock, Database};
use parking_lot::{Mutex, RwLock};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use tokio::sync::OnceCell;

use crate::error::{Kind, Result, StoreError};
use crate::files::Files;
use crate::following::carry_waiting;
use crate::garden_profiles::check_seed_profile_write;
use crate::home_store::{HomeStore, read_settings};
use crate::launch_desktops::BindingsHook;
use crate::machine_store::{
    MACHINE_DB_FILE_NAME, MachineStore, read_machine_id, read_machine_settings,
};
use crate::mirror_db::{MIRROR_DB_FILE_NAME, MirrorState, load_mirror_state};
use crate::mirror_store::MirrorStore;
use crate::profiles::ProfilesMemory;
use crate::said::SaidFile;
use crate::session_monitor_cost::CostEntry;
use crate::session_rows::SessionRows;
use crate::sql::KEPT_STATEMENTS;
use crate::started::StartedSessions;
use crate::writes::Writes;

/// Go's pool holds 16 connections to each file for all its reads. Here 8 read under the lock and 8 without it.
const READERS: usize = 8;

pub type OpenMirror =
    Box<dyn Fn(&Fs, &Path) -> std::result::Result<Connection, String> + Send + Sync>;

/// The databases of one attn folder, brought to this build's schema. The connections become the writer's.
pub struct Opened {
    /// Where home.db is, or `:memory:`. The other two are beside it.
    pub path: PathBuf,
    pub home: Connection,
    pub machine: Connection,
    pub mirror: Option<Connection>,
}

pub struct Options {
    pub clock: Clock,
    pub logf: Logf,
    /// Makes mirror.db when the first copy arrives on a machine that has none.
    pub open_mirror: OpenMirror,
}

/// Go's Store. A clone is the same store.
#[derive(Clone)]
pub struct Store(pub(crate) Arc<Shared>);

/// What the store, the home, the mirror and the machine store have in common.
///
/// Memory that a task reads has a short lock of its own. It is changed only on the writer's thread, after the commit and
/// before the store's lock goes, so nobody hears of a change before the memory has it.
pub struct Shared {
    pub(crate) db: Arc<Database>,
    closed: OnceCell<Result<()>>,
    pub(crate) documents: Arc<DocStore>,
    path: PathBuf,
    pub(crate) clock: Clock,
    logf: Logf,
    pub(crate) open_mirror: OpenMirror,
    pub(crate) writes: Arc<Writes>,
    pub(crate) home_settings: RwLock<BTreeMap<String, String>>,
    pub(crate) machine_id: String,
    /// Go's MachineStore.mu, always taken after the store's lock.
    pub(crate) machine_lock: RwLock<()>,
    pub(crate) machine_settings: RwLock<BTreeMap<String, String>>,
    pub(crate) mirror: RwLock<MirrorState>,
    pub(crate) copied_session_seq: Mutex<HashMap<SessionID, i64>>,
    pub(crate) live_costs: Mutex<HashMap<SessionID, CostEntry>>,
    pub(crate) session_rows: SessionRows,
    pub(crate) started_sessions: Mutex<StartedSessions>,
    pub(crate) terminal_bindings: Mutex<Option<BindingsHook>>,
    pub(crate) profiles: ProfilesMemory,
    pub(crate) said: SaidFile,
}

pub(crate) fn home_setting(key: &str) -> std::result::Result<bool, String> {
    Ok(setting::class_of(key) == Class::Home)
}

pub(crate) fn in_memory(path: &Path) -> bool {
    path == Path::new(":memory:")
}

impl Shared {
    pub(crate) fn log(&self, text: impl std::fmt::Display) {
        (self.logf)(format!("[store] {text}"));
    }

    /// For a method that answers without an error: Go logs it and answers with nothing.
    pub(crate) fn or_log<T: Default>(&self, doing: impl std::fmt::Display, done: Result<T>) -> T {
        done.unwrap_or_else(|err| {
            self.log(format!("{doing}: {err}"));
            T::default()
        })
    }

    pub(crate) fn home_path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn beside_home(&self, name: &str) -> PathBuf {
        if in_memory(&self.path) {
            return self.path.clone();
        }
        self.path.with_file_name(name)
    }

    /// Where Go holds Store.mu. Each statement commits by itself unless the closure begins a transaction. The lock goes
    /// when the closure returns, so what it changes in memory after its commit is seen together with the rows.
    pub(crate) async fn locked<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&mut Files) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        self.db
            .write_files(move |open| work(&mut Files::new(open, &store)))
            .await
    }

    /// Where Go holds Store.mu for reading. The home's rows are those of one moment.
    pub(crate) async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Files) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.read_tx(move |files, _| work(files)).await
    }

    /// `read` for work that takes the home's transaction.
    pub(crate) async fn read_tx<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Files, &Transaction) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        self.db
            .read_files(move |open| {
                let mut files = Files::new(open, &store);
                files.see_mirror()?;
                in_one_moment(&files, work)
            })
            .await
    }

    /// Where Go reads home.db without a lock. Never the event log: a change is in memory only when the lock goes, so who
    /// reads an event without it can ask the memory too early.
    pub(crate) async fn unlocked_read<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.db.snapshot(move |home| work(home)).await
    }

    /// Where Go writes without a lock.
    pub(crate) async fn unlocked_write<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Files) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        self.db
            .write_files_unlocked(move |open| work(&Files::new(open, &store)))
            .await
    }

    /// Where Go holds MachineStore.mu and not Store.mu.
    pub(crate) async fn machine_locked<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Files) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.unlocked_write(move |files| files.under_machine_lock(|| work(files)))
            .await
    }

    /// Where Go holds MachineStore.mu for reading and not Store.mu.
    pub(crate) async fn machine_read<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Files) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        self.db
            .snapshot_files(move |open| {
                let files = Files::new(open, &store);
                let _reading = store.machine_lock.read();
                work(&files)
            })
            .await
    }
}

/// A read whose statements all see home.db as the first one did.
fn in_one_moment<T>(
    files: &Files,
    work: impl FnOnce(&Files, &Transaction) -> Result<T>,
) -> Result<T> {
    let moment = Transaction::new_unchecked(files.home(), TransactionBehavior::Deferred)?;
    work(files, &moment)
}

impl Store {
    /// Go's newDBStore.
    pub fn over(opened: Opened, options: Options) -> Result<Store> {
        let Opened {
            path,
            mut home,
            machine,
            mut mirror,
        } = opened;
        let writes = Arc::new(Writes::default());
        writes.watch_home(&mut home)?;
        let home_settings = read_settings(&home)?;
        let machine_settings = read_machine_settings(&machine)?;
        let machine_id = read_machine_id(&machine, &home)?;
        carry_waiting(&home, &machine, options.clock.now(), |line| {
            (options.logf)(format!("[store] {line}"));
        });
        let state = match &mut mirror {
            Some(mirror) => {
                writes.watch_mirror(mirror)?;
                load_mirror_state(mirror)?
            }
            None => MirrorState::default(),
        };
        let reading = || -> Vec<Opening> {
            if in_memory(&path) {
                return Vec::new();
            }
            (0..READERS)
                .map(|_| {
                    let home = path.clone();
                    let machine = path.with_file_name(MACHINE_DB_FILE_NAME);
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "store initialization runs on the dedicated database thread"
                    )]
                    let open = move || {
                        files::here(|fs| {
                            let reader = |path: &Path| db::connect_reader(fs, path, home_setting);
                            Ok(keeping_statements(Connections {
                                home: reader(&home)?,
                                mirror: None,
                                machine: Some(reader(&machine)?),
                            }))
                        })
                    };
                    Box::new(open) as Opening
                })
                .collect()
        };
        let (readers, snapshots) = (reading(), reading());
        let writer = keeping_statements(Connections {
            home,
            mirror,
            machine: Some(machine),
        });
        let db = Arc::new(Database::over(writer, readers, snapshots)?);
        let documents = DocStore::new(docstore::Options {
            db: db.clone(),
            clock: options.clock.clone(),
            logf: options.logf.clone(),
            check: check_seed_profile_write,
        });
        Ok(Store(Arc::new(Shared {
            closed: OnceCell::new(),
            db,
            documents: Arc::new(documents),
            path,
            clock: options.clock,
            logf: options.logf,
            open_mirror: options.open_mirror,
            writes,
            home_settings: RwLock::new(home_settings),
            machine_id,
            machine_lock: RwLock::default(),
            machine_settings: RwLock::new(machine_settings),
            mirror: RwLock::new(state),
            copied_session_seq: Mutex::default(),
            live_costs: Mutex::default(),
            session_rows: SessionRows::default(),
            started_sessions: Mutex::default(),
            terminal_bindings: Mutex::default(),
            profiles: ProfilesMemory::default(),
            said: SaidFile::default(),
        })))
    }

    /// The threads and the lock, for the event log and the documents, which are attn-rt's.
    pub fn database(&self) -> Arc<Database> {
        self.0.db.clone()
    }

    pub fn home(&self) -> HomeStore {
        HomeStore(self.0.clone())
    }

    pub fn machine(&self) -> MachineStore {
        MachineStore(self.0.clone())
    }

    pub fn mirror(&self) -> MirrorStore {
        MirrorStore(self.0.clone())
    }

    pub fn database_path(&self) -> &Path {
        &self.0.path
    }

    pub fn machine_id(&self) -> &str {
        &self.0.machine_id
    }

    /// Saves the costs that are only in memory, refuses new work, waits for what is queued, and brings what the WALs hold
    /// into the databases. A second call answers as the first did.
    pub async fn close(&self) -> Result<()> {
        let closing = async || {
            let flushed = match self.flush_session_costs().await {
                Err(err) if !err.is(Kind::Closed) => Err(err),
                _ => Ok(()),
            };
            let said = self.said().close().await;
            self.0.db.close().await;
            flushed.and(said).and(self.checkpoint().await)
        };
        self.0.closed.get_or_init(closing).await.clone()
    }

    /// Threads that close their connections at once can each skip SQLite's own checkpoint.
    async fn checkpoint(&self) -> Result<()> {
        if in_memory(&self.0.path) {
            return Ok(());
        }
        let mirror = self.0.mirror.read().exists;
        let files = [
            mirror.then(|| self.0.beside_home(MIRROR_DB_FILE_NAME)),
            Some(self.0.beside_home(MACHINE_DB_FILE_NAME)),
            Some(self.0.path.clone()),
        ];
        let failed = files::run(move |fs| {
            let checkpoint = |path: PathBuf| attn_schema::sqlite::checkpoint(fs, &path).err();
            let failed = files.into_iter().flatten().filter_map(checkpoint);
            failed.map(|err| err.to_string()).collect::<Vec<_>>()
        });
        match failed.await.join("\n") {
            none if none.is_empty() => Ok(()),
            failed => Err(StoreError::new(failed)),
        }
    }

    pub fn setting(&self, key: &str) -> String {
        if setting::class_of(key) == Class::Machine {
            return self.machine().setting(key).unwrap_or_default();
        }
        self.home().setting(key)
    }

    pub fn all_settings(&self) -> BTreeMap<String, String> {
        let mut settings = self.home().all_settings();
        settings.extend(self.machine().all_settings());
        settings
    }

    /// The facts are saved with the setting, in its transaction.
    pub async fn set_setting(&self, key: &str, value: &str, facts: Vec<Event>) -> Result<()> {
        let (key, value) = (key.to_string(), value.to_string());
        let set = move |files: &mut Files| {
            if files.store.mirror.read().has_setting(&key) {
                return Err(StoreError::new(format!(
                    "set setting {}: cannot write copied settings row {key}",
                    attn_rt::golang::quote(&key)
                )));
            }
            if setting::class_of(&key) != Class::Machine {
                return files.set_home_setting(&key, &value, &facts);
            }
            files.under_machine_lock(|| files.set_machine_setting(&key, &value, facts))?;
            files.carry_following();
            Ok(())
        };
        self.0.locked(set).await
    }

    pub async fn delete_setting(&self, key: &str, facts: Vec<Event>) -> Result<()> {
        let key = key.to_string();
        let delete = move |files: &mut Files| {
            if files.store.mirror.read().has_setting(&key) {
                return files.append_home_facts(&facts);
            }
            let log = |err: StoreError| {
                let key = attn_rt::golang::quote(&key);
                files.store.log(format!("DeleteSetting {key}: {err}"));
            };
            if setting::class_of(&key) == Class::Machine {
                files
                    .under_machine_lock(|| files.delete_machine_setting(&key, facts))
                    .unwrap_or_else(log);
                files.carry_following();
                return Ok(());
            }
            files.delete_home_setting(&key).unwrap_or_else(log);
            files.append_home_facts(&facts)
        };
        self.0.locked(delete).await
    }

    pub fn copied_setting(&self, key: &str, home: &str) -> String {
        self.mirror().copied_setting(key, home)
    }

    pub fn copied_settings(&self, home: &str) -> BTreeMap<String, String> {
        self.mirror().copied_settings(home)
    }
}

fn keeping_statements(files: Connections) -> Connections {
    for conn in [
        Some(&files.home),
        files.mirror.as_ref(),
        files.machine.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        conn.set_prepared_statement_cache_capacity(KEPT_STATEMENTS);
    }
    files
}
