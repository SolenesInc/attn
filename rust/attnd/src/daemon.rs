mod bus;
mod bus_pin_alarm;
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

use attn_rt::bus::{Bus, Logf, Rules, Subscription};
use attn_rt::docstore::{self, DocStore};
use attn_rt::files::{self, Fs};
use attn_rt::receive::Commands;
use attn_rt::snapshots::Snapshots;
use attn_rt::{Clock, Lifetime, clock};
use parking_lot::Mutex;

use crate::daemonctl::StartupSignal;
use crate::logging::LogFile;
use crate::ptybackend::{TerminalTheme, WorkerBackend, WorkerBackendConfig};
use crate::sessionmonitor::Registry;
use crate::store::Store;
use crate::{buildinfo, config, unconverted};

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
    log: Arc<LogFile>,
    _pid_file: File,
}

fn acquire_pid_lock(fs: &Fs, path: &Path) -> Result<File, String> {
    let mut file = fs
        .open(
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false),
            path,
        )
        .map_err(|err| format!("open PID file: {err}"))?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let named = fs.read_to_string(path).unwrap_or_default();
        return Err(format!(
            "daemon already running (pid {})",
            if named.trim().is_empty() {
                "unknown"
            } else {
                named.trim()
            }
        ));
    }
    let record = |file: &mut File| {
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(std::process::id().to_string().as_bytes())?;
        file.sync_all()
    };
    record(&mut file).map_err(|err| format!("write PID: {err}"))?;
    Ok(file)
}

/// What the daemon opens before anything runs, in this order: only the holder of the PID lock may touch the rest.
struct Opened {
    data_root: PathBuf,
    log: Arc<LogFile>,
    pid_file: File,
    client_token: String,
    daemon_instance_id: String,
    store: Store,
}

impl Opened {
    fn open(fs: &Fs, data_root: PathBuf) -> Result<Opened, String> {
        fs.create_dir_all(&data_root, 0o700)
            .map_err(|err| format!("create data directory {}: {err}", data_root.display()))?;
        let log = LogFile::open(fs, &data_root.join("daemon.log"))
            .map_err(|err| format!("open the log: {err}"))?;
        let pid_path = data_root.join("attn.pid");
        let pid_file =
            acquire_pid_lock(fs, &pid_path).map_err(|err| format!("acquire PID lock: {err}"))?;
        log.logf(&format!(
            "Acquired PID lock (PID {}, file {})",
            std::process::id(),
            pid_path.display()
        ));
        let client_token = config::ensure_client_token(fs, &data_root)
            .map_err(|err| format!("ensure client token: {err}"))?;
        let daemon_instance_id = config::ensure_daemon_id(fs, &data_root)
            .map_err(|err| format!("ensure daemon id: {err}"))?;
        let store =
            Store::open(fs, &data_root).map_err(|err| format!("open the database: {err}"))?;
        Ok(Opened {
            data_root,
            log: Arc::new(log),
            pid_file,
            client_token,
            daemon_instance_id,
            store,
        })
    }
}

impl Daemon {
    pub async fn start(signal: &mut StartupSignal) -> Result<Arc<Daemon>, String> {
        let Opened {
            data_root,
            log,
            pid_file,
            client_token,
            daemon_instance_id,
            store,
        } = files::run(|fs| Opened::open(fs, config::data_dir())).await?;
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
        let d = Arc::new(Daemon {
            data_root,
            clock: clock::process(),
            life: Lifetime::new(),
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
            snapshots: Default::default(),
            recovery: Mutex::new(recovery::Recovery::pending()),
            theme: Default::default(),
            transports: Lifetime::new(),
            stopping: AtomicBool::new(false),
            log,
            _pid_file: pid_file,
        });
        d.load_terminals().await?;
        d.start_event_bus().await?;
        d.backend
            .set_hooks(Arc::new(pty_exit::TerminalHooks(Arc::downgrade(&d))));
        socket::listen(&d).await?;
        websocket::listen(&d).await?;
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
            recovering.startup_recovery().await
        });
        d.watch_event_bus();
        signal.ready();
        d.logf(&format!("daemon started: {}", d.home_build()));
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
