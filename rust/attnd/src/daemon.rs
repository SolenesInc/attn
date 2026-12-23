mod bus;
mod bus_pin_alarm;
mod callers;
mod commands;
mod diagnostics;
mod documents;
mod launch;
mod projections;
mod pty_exit;
mod pty_size_owner;
mod recovery;
mod session_close;
mod session_lifecycle;
mod socket;
mod terminals;
mod websocket;
mod ws_bus;
mod ws_hello;
mod ws_pty;

use std::fs::{File, OpenOptions};
use std::io::{Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use attn_rt::bus::{Bus, Logf, Rules, Subscription};
use attn_rt::docstore::{self, DocStore};
use attn_rt::files::{self, Fs};
use attn_rt::receive::Commands;
use attn_rt::snapshots::Snapshots;
use attn_rt::{Clock, Lifetime, clock, golang, pausepoint};
use parking_lot::Mutex;

use crate::daemonctl::StartupSignal;
use crate::logging::LogFile;
use crate::ptybackend::{TerminalTheme, WorkerBackend, WorkerBackendConfig};
use crate::sessionmonitor::Registry;
use crate::store::Store;
use crate::{buildinfo, config, pausepoints, unconverted};

pub struct Daemon {
    pub data_root: PathBuf,
    pub clock: Clock,
    pub life: Lifetime,
    pub store: Arc<Store>,
    pub bus: Arc<Bus>,
    pub documents: Arc<DocStore>,
    rules: Rules<Daemon>,
    listeners: Mutex<Vec<Subscription>>,
    pub backend: Arc<WorkerBackend>,
    commands: Commands<Daemon>,
    pub client_token: String,
    pub daemon_instance_id: String,
    pub debug_logging: bool,
    pub hub: websocket::WsHub,
    pub terminals: terminals::TerminalRegistry,
    pub pty_sizes: pty_size_owner::TerminalSizes,
    pub lifecycles: Arc<session_lifecycle::SessionLifecycles>,
    pub terminal_ends: attn_rt::KeyedLocks<String>,
    pub monitors: attn_rt::KeyedLocks<String>,
    pub session_monitors: Arc<Registry>,
    snapshots: Snapshots,
    recovery: Mutex<recovery::Recovery>,
    theme: Mutex<TerminalTheme>,
    transports: Lifetime,
    stopping: AtomicBool,
    started: AtomicBool,
    log: Arc<LogFile>,
    _pid_file: File,
}

// Go's own numbers and receipts. A gone daemon's child keeps the lock only until its exec closes the inherited descriptor:
// at most 38 ms over 16 such holds, on 4 CPUs shared with 12 busy loops (2026-11-05).
const PID_LOCK_RELEASE_TRIPWIRE: Duration = Duration::from_secs(5);
// A daemon names itself in the PID file 3 to 11 ms after it takes the lock, fsync included, over 3 starts (2026-12-21).
const PID_FILE_REREAD: Duration = Duration::from_millis(10);
const UNNAMED_PID: &str = "unknown";

pub enum StartError {
    AlreadyRunning(String),
    Failed(String),
}

impl From<String> for StartError {
    fn from(err: String) -> StartError {
        StartError::Failed(err)
    }
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::AlreadyRunning(holder) => {
                write!(f, "acquire PID lock: daemon already running{holder}")
            }
            StartError::Failed(err) => f.write_str(err),
        }
    }
}

fn named_pid(fs: &Fs, path: &Path) -> String {
    let named = fs.read_to_string(path).unwrap_or_default();
    match named.trim() {
        "" => UNNAMED_PID.into(),
        pid => pid.into(),
    }
}

fn names_gone_process(named: &str) -> bool {
    named.parse().is_ok_and(|pid: i32| {
        pid > 0
            && unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    })
}

enum PidLock {
    Taken,
    Running(String),
    LeftBy(String),
}

fn try_pid_lock(fs: &Fs, path: &Path, file: &File) -> PidLock {
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return PidLock::Taken;
    }
    let named = named_pid(fs, path);
    if names_gone_process(&named) {
        PidLock::LeftBy(named)
    } else {
        PidLock::Running(named)
    }
}

/// A daemon that is gone may have left the lock with its child for a moment. Until then a new holder may not have named
/// itself yet, so only a named process that lives counts as a running daemon.
async fn lock_pid_file(path: &Path, mut file: File) -> Result<File, StartError> {
    let mut release = None;
    let mut left_by = None;
    loop {
        let at = path.to_path_buf();
        let (tried, lock) = files::run(move |fs| {
            let lock = try_pid_lock(fs, &at, &file);
            (file, lock)
        })
        .await;
        file = tried;
        let gone = match lock {
            PidLock::Taken => return Ok(file),
            PidLock::Running(pid) if left_by.is_none() || pid != UNNAMED_PID => {
                return Err(StartError::AlreadyRunning(format!(" (pid {pid})")));
            }
            PidLock::Running(_) => left_by.clone().unwrap_or_default(),
            PidLock::LeftBy(pid) => left_by.get_or_insert(pid).clone(),
        };
        let release = release.get_or_insert_with(|| {
            clock::process().new_timer("pid-lock-release", PID_LOCK_RELEASE_TRIPWIRE)
        });
        tokio::select! {
            biased;
            _ = release.fired() => {
                return Err(StartError::AlreadyRunning(format!(
                    ": pid {gone} is gone, but something else held {} for {}",
                    path.display(),
                    golang::duration_string(PID_LOCK_RELEASE_TRIPWIRE)
                )));
            }
            () = tokio::time::sleep(PID_FILE_REREAD) => {}
        }
    }
}

async fn acquire_pid_lock() -> Result<(File, PathBuf), StartError> {
    let path = config::socket_path().with_file_name("attn.pid");
    let at = path.clone();
    let file = files::run(move |fs| {
        fs.open(
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false),
            at,
        )
    })
    .await
    .map_err(|err| format!("acquire PID lock: open PID file: {err}"))?;
    let mut file = lock_pid_file(&path, file).await?;
    pausepoint::at(pausepoints::PID_LOCK_TAKEN).await;
    let file = files::run(move |_| {
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(std::process::id().to_string().as_bytes())?;
        file.sync_all()?;
        Ok::<_, std::io::Error>(file)
    })
    .await
    .map_err(|err| format!("acquire PID lock: write PID: {err}"))?;
    Ok((file, path))
}

/// What the daemon opens before anything runs, once it holds the PID lock.
struct Opened {
    client_token: String,
    daemon_instance_id: String,
    store: Store,
}

impl Opened {
    fn open(fs: &Fs, data_root: &Path) -> Result<Opened, StartError> {
        let client_token = config::ensure_client_token(fs, data_root)
            .map_err(|err| format!("ensure client token: {err}"))?;
        let daemon_instance_id = config::ensure_daemon_id(fs, data_root)
            .map_err(|err| format!("ensure daemon id: {err}"))?;
        let store =
            Store::open(fs, data_root).map_err(|err| format!("open the database: {err}"))?;
        Ok(Opened {
            client_token,
            daemon_instance_id,
            store,
        })
    }
}

fn open_log(fs: &Fs, data_root: &Path) -> Result<Arc<LogFile>, String> {
    fs.create_dir_all(data_root, 0o700)
        .map_err(|err| format!("create data directory {}: {err}", data_root.display()))?;
    LogFile::open(fs, &data_root.join("daemon.log"))
        .map(Arc::new)
        .map_err(|err| format!("open the log: {err}"))
}

impl Daemon {
    pub async fn start(signal: &mut StartupSignal) -> Result<Arc<Daemon>, StartError> {
        let root = config::data_dir();
        let log = files::run(move |fs| open_log(fs, &root)).await?;
        let started = Daemon::start_logging_to(log.clone()).await;
        match &started {
            Ok(d) => {
                d.started.store(true, Ordering::Release);
                signal.ready();
                d.logf(&format!("daemon started: {}", d.home_build()));
                for (part, instead) in unconverted::PARTS_LEFT_OUT {
                    d.logf(&format!("not converted: {part}; {instead}"));
                }
            }
            Err(err) => {
                log.logf(&format!("daemon start failed: {err}"));
                log.flush().await;
            }
        }
        started
    }

    async fn start_logging_to(log: Arc<LogFile>) -> Result<Arc<Daemon>, StartError> {
        let data_root = config::data_dir();
        let (pid_file, pid_path) = acquire_pid_lock().await?;
        log.logf(&format!(
            "Acquired PID lock (PID {}, file {})",
            std::process::id(),
            pid_path.display()
        ));
        let root = data_root.clone();
        let Opened {
            client_token,
            daemon_instance_id,
            store,
        } = files::run(move |fs| Opened::open(fs, &root)).await?;
        let store = Arc::new(store);
        let logs = log.clone();
        let logf: Logf = Arc::new(move |message| logs.logf(&message));
        let bus = bus::open(store.home(), logf.clone()).await;
        let documents = DocStore::new(docstore::Options {
            db: store.home(),
            clock: clock::process(),
            logf: logf.clone(),
            check: unconverted::check_document,
        });
        let hosts = WorkerBackendConfig {
            data_root: data_root.clone(),
            daemon_instance_id: daemon_instance_id.clone(),
            binary_path: std::env::var("ATTN_PTY_HOST_BINARY")
                .ok()
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            logf,
        };
        let tasks = Lifetime::new();
        let backend = files::run(move |fs| WorkerBackend::new_shared_host(fs, hosts, tasks))
            .await
            .map_err(|err| format!("terminal host: {err}"))?;
        let life = Lifetime::new();
        let d = Arc::new(Daemon {
            data_root,
            clock: clock::process(),
            life: life.clone(),
            store,
            bus,
            documents: Arc::new(documents),
            rules: bus::rules(),
            listeners: Default::default(),
            backend,
            commands: commands::commands(),
            client_token,
            daemon_instance_id,
            debug_logging: std::env::var("DEBUG")
                .is_ok_and(|level| level == "debug" || level == "trace"),
            hub: websocket::WsHub::default(),
            terminals: Default::default(),
            pty_sizes: Default::default(),
            lifecycles: Default::default(),
            terminal_ends: Default::default(),
            monitors: Default::default(),
            session_monitors: Arc::new(Registry::new(clock::process())),
            snapshots: Snapshots::new(life),
            recovery: Mutex::new(recovery::Recovery::pending()),
            theme: Default::default(),
            transports: Lifetime::new(),
            stopping: AtomicBool::new(false),
            started: AtomicBool::new(false),
            log,
            _pid_file: pid_file,
        });
        d.load_terminals().await?;
        d.start_event_bus().await?;
        let previous = d.previous_run().await?;
        d.backend
            .set_hooks(Arc::new(pty_exit::TerminalHooks(Arc::downgrade(&d))));
        let http = websocket::bind().await?;
        socket::listen(&d).await?;
        websocket::serve(&d, http);
        diagnostics::listen(&d).await;
        let resolving = d.clone();
        d.life.go("runSessionResolver", async move {
            resolving
                .session_monitors
                .run(&resolving.life, |session, state| {
                    resolving.publish_resolution(session, state)
                })
                .await
        });
        let recovering = d.clone();
        d.life.go("startupRecovery", async move {
            recovering.startup_recovery(previous).await
        });
        d.watch_event_bus();
        Ok(d)
    }

    async fn load_terminals(self: &Arc<Self>) -> Result<(), String> {
        let shown = Arc::downgrade(self);
        self.store.on_terminal_bindings(Box::new(move |bindings| {
            if let Some(d) = shown.upgrade() {
                d.terminals.sync(&bindings);
            }
        }));
        self.terminals.sync(
            &self
                .store
                .terminal_bindings()
                .await
                .map_err(|err| err.to_string())?,
        );
        Ok(())
    }

    pub fn logf(&self, message: &str) {
        self.log.logf(message);
    }

    pub fn home_build(&self) -> String {
        format!(
            "{} (source {}, protocol {})",
            buildinfo::VERSION,
            buildinfo::SOURCE_FINGERPRINT,
            attn_protocol::PROTOCOL_VERSION
        )
    }

    pub fn has_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }

    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    pub fn terminal_theme(&self) -> TerminalTheme {
        self.theme.lock().clone()
    }

    /// Go's Daemon.Stop: refuse new work, end the connections, wait for every task, then close what they used.
    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        self.life.end();
        self.hub.close_all();
        self.life.wait(|message| self.logf(message)).await;
        self.transports.end();
        self.transports.wait(|message| self.logf(message)).await;
        self.backend.shutdown().await;
        self.stop_event_bus().await;
        self.store.close().await;
        let _ = files::run(|fs| fs.remove_file(config::socket_path())).await;
        self.logf("daemon stopped");
        self.log.flush().await;
    }
}
