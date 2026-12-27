pub mod app_requests;
mod awaited;
mod backup;
mod bus;
mod bus_pin_alarm;
pub mod command_scope;
mod commands;
mod commands_settings;
mod daemon_run;
mod desktop_audio_settings;
mod diagnostics;
mod enrollment;
pub mod facts;
pub mod features;
mod freed_memory;
mod held_work;
mod home_name;
mod home_role;
mod job_queue;
mod legacy_task_import;
mod login_env;
mod machine_names;
pub mod machine_path;
mod machine_setting_keys;
mod migration_failure;
mod profile_action;
mod profiles;
pub mod projections;
mod pty_exit;
mod pty_settings;
pub mod recovery;
pub mod route;
mod run_command;
mod settings_list;
mod settings_registry;
pub mod shared_call;
mod steps;
mod warnings;
pub mod websocket;
mod ws_bus;
mod ws_hello;
mod ws_settings;

pub use features::{End, Features, FirstPart, Runs, WHOLE_MACHINE};
pub use freed_memory::FreedMemory;
pub use home_name::home_display_name;
pub use machine_names::refuse_machine_name;
pub use profile_action::{ProfileActionOutcome, ProfileActionResult};
pub use route::{BRIDGE_CALL, Nothing};
pub use settings_registry::{
    CONTEXT_WINDOW_CAPS, canonicalize_for_comparison, check_bounded_int,
    harness_of_executable_setting, in_data_folder, lookup_setting, normalize_external_root,
};
pub use steps::Step;
pub use ws_settings::setting_shapes_crew_launch;

use std::fs::{File, OpenOptions};
use std::io::{Seek, Write};
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use attn_foundation::command::Layer;
use attn_foundation::logging::Logger;
use attn_foundation::{buildinfo, config};
use attn_rt::bus::{Bus, Logf, Subscription};
use attn_rt::docstore::DocStore;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::snapshots::Snapshots;
use attn_rt::{Clock, Lifetime, clock, golang, pausepoint, socket};
use attn_store::{Secrets, Store};
use attn_terminals::ptybackend::{WorkerBackend, WorkerBackendConfig};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Map, Value};
use tokio::net::UnixListener;

use crate::agents::{Agents, ChatAgents};
use crate::asks::Asks;
use crate::conversations::Conversations;
use crate::crew::Crew;
use crate::delegation::Delegation;
use crate::desktops_files::DesktopsFiles;
use crate::machines::Machines;
use crate::modules::Modules;
use crate::monitor::Monitors;
use crate::pausepoints;
use crate::phones::Phones;
use crate::plugins::Plugins;
use crate::repositories::Repositories;
use crate::sessions::{HostParts, Sessions, spawn_routing_env};
use crate::terminals::Terminals;
use attn_machine::daemonctl::{HarnessListeners, StartupSignal};
use attn_network::enrollment::{Status, ensure_daemon_id};

pub const STOPPING: &str = "the daemon is stopping; retry once it is back";

pub use bus::COMPACTABLE;

// SAFETY: is_shared checks each field. Without the impls rustc proves the same again for each future that holds a Daemon:
// 196 s for this crate, against 136 s (landing-runner, quiet, debug, 2026-12-27).
macro_rules! shared_between_threads {
    (pub struct $name:ident { $($(#[$about:meta])* $access:vis $field:ident: $held:ty,)* }) => {
        pub struct $name { $($(#[$about])* $access $field: $held,)* }
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}
        const _: () = {
            const fn is_shared<T: Send + Sync>() {}
            $(is_shared::<$held>();)*
        };
    };
}

shared_between_threads! {
pub struct Daemon {
    /// The folder of the socket, and of what belongs to the daemon that serves it.
    pub data_root: PathBuf,
    /// attn's data folder. ATTN_SOCKET_PATH can put the socket, and so data_root, in another.
    pub data_dir: PathBuf,
    pub clock: Clock,
    pub life: Lifetime,
    pub store: Store,
    pub secrets: Secrets,
    pub home_name: String,
    pub bus: Arc<Bus>,
    pub documents: Arc<DocStore>,
    pub open_documents: crate::documents::OpenDocuments,
    pub features: Features,
    pub home: crate::home::Home,
    pub catalog: Layer,
    pub role: home_role::HomeRole,
    enrollment: Mutex<Status>,
    pub jobs: job_queue::JobQueue,
    pin_episodes: Mutex<attn_rt::bus::PinEpisodes>,
    warnings: Mutex<Vec<attn_protocol::DaemonWarning>>,
    listeners: Mutex<Vec<Subscription>>,
    pub backend: Arc<WorkerBackend>,
    pub client_token: String,
    pub daemon_instance_id: String,
    pub started_at: SystemTime,
    pub ws_port: String,
    /// Where it serves HTTP, once it does. The port of the settings can be 0, for any that is free.
    pub http_address: OnceLock<SocketAddr>,
    pub harness_listeners: HarnessListeners,
    pub debug_logging: bool,
    pub hub: websocket::WsHub,
    pub terminals: Terminals,
    pub sessions: Sessions,
    pub asks: Asks,
    pub conversations: Conversations,
    pub phones: Phones,
    pub crew: Crew,
    pub modules: Modules,
    pub chats: ChatAgents,
    pub monitors: Monitors,
    pub plugins: Plugins,
    pub repositories: Repositories,
    pub delegation: Delegation,
    pub desktops_files: DesktopsFiles,
    pub machines: Machines,
    pub agents: Agents,
    pub garden: crate::garden::Garden,
    pub snapshots: Snapshots,
    recovery: Mutex<recovery::Recovery>,
    pub login_env: Arc<login_env::LoginEnv>,
    pub run: OnceLock<daemon_run::Run>,
    last_backup_at: Mutex<Option<SystemTime>>,
    /// What serves connections and processes. It never ends.
    pub transports: Lifetime,
    /// Listens from before the app can connect, so that a command sent meanwhile waits instead of failing.
    unserved_socket: Mutex<Option<UnixListener>>,
    started: AtomicBool,
    log: Arc<Logger>,
    pub pid_file: File,
}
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

/// The home's unit starts a daemon beside one that a person started, and it takes over when that one goes.
async fn await_running_daemon_exit(
    path: &Path,
    file: File,
    log: &Logger,
) -> Result<File, StartError> {
    let at = path.to_path_buf();
    let pid = files::run(move |fs| named_pid(fs, &at)).await;
    #[expect(
        clippy::print_stderr,
        reason = "a person who started it by hand waits here before it runs; the log says it too"
    )]
    {
        eprintln!("attn daemon: waiting for the running daemon (pid {pid}) to exit");
    }
    log.info(&format!(
        "home unit: waiting for the running daemon (pid {pid}) to exit"
    ));
    let locked = files::run(move |_| {
        loop {
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(file);
            }
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    });
    locked
        .await
        .map_err(|err| format!("acquire PID lock: {err}").into())
}

/// A daemon that is gone may have left the lock with its child for a moment. Until then a new holder may not have named
/// itself yet, so only a named process that lives counts as a running daemon.
#[expect(
    clippy::disallowed_methods,
    reason = "it polls a lock that another process holds"
)]
async fn lock_pid_file(
    path: &Path,
    mut file: File,
    by_home_unit: bool,
    log: &Logger,
) -> Result<File, StartError> {
    let mut release = None;
    let mut left_by = None;
    let mut waited_from: Option<Instant> = None;
    loop {
        let at = path.to_path_buf();
        let (tried, lock) = files::run(move |fs| {
            let lock = try_pid_lock(fs, &at, &file);
            (file, lock)
        })
        .await;
        file = tried;
        let gone = match lock {
            PidLock::Taken => {
                if let Some(began) = waited_from {
                    let waited = golang::duration_string(began.elapsed());
                    log.info(&format!(
                        "PID lock came free {waited} after its daemon was gone"
                    ));
                }
                return Ok(file);
            }
            PidLock::Running(_) | PidLock::LeftBy(_) if by_home_unit => {
                return await_running_daemon_exit(path, file, log).await;
            }
            PidLock::Running(pid) if left_by.is_none() || pid != UNNAMED_PID => {
                return Err(StartError::AlreadyRunning(format!(" (pid {pid})")));
            }
            PidLock::Running(_) => left_by.clone().unwrap_or_default(),
            PidLock::LeftBy(pid) => left_by.get_or_insert(pid).clone(),
        };
        waited_from.get_or_insert_with(Instant::now);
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

async fn acquire_pid_lock(by_home_unit: bool, log: &Logger) -> Result<(File, PathBuf), StartError> {
    let path = PathBuf::from(config::pid_path());
    let at = path.clone();
    let file = files::run(move |fs| {
        fs.open(
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o644),
            at,
        )
    })
    .await
    .map_err(|err| format!("acquire PID lock: open PID file: {err}"))?;
    let mut file = lock_pid_file(&path, file, by_home_unit, log).await?;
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
    home_name: String,
    enrollment: Status,
}

impl Opened {
    fn open(fs: &Fs, data_root: &Path, logf: Logf) -> Result<Opened, StartError> {
        let root = data_root.to_string_lossy();
        let client_token = config::ensure_client_token(fs, &root)
            .map_err(|err| format!("ensure client token: {err}"))?;
        let daemon_instance_id = ensure_daemon_id(fs, &root)
            .map_err(|err| format!("ensure daemon instance id: {err}"))?;
        crate::home::settle_home_move_at_start(fs, data_root, &daemon_instance_id, &logf)?;
        let (store, home_name) = migration_failure::open_store(fs, data_root, logf)?;
        let enrollment = enrollment::ensure(fs, &root, &daemon_instance_id, store.machine_id())?;
        Ok(Opened {
            client_token,
            daemon_instance_id,
            store,
            home_name,
            enrollment,
        })
    }
}

fn open_log(fs: &Fs, data_root: &Path) -> Result<Arc<Logger>, String> {
    fs.create_dir_all(data_root, 0o700)
        .map_err(|err| format!("create data directory {}: {err}", data_root.display()))?;
    Logger::open(fs, &config::log_path())
        .map(Arc::new)
        .map_err(|err| format!("open the log: {err}"))
}

/// The fields of a message, for a snapshot.
pub fn fields_of(message: &impl Serialize) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(message) {
        Ok(Value::Object(fields)) => Ok(fields),
        Ok(_) => Err("the message is no object".into()),
        Err(err) => Err(err.to_string()),
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::RemoveLegacyStateFile, |d, _| async move {
        d.remove_legacy_state_file().await;
        Ok(())
    });
    ws_hello::register(f);
    run_command::register(f);
    settings_registry::register(f);
    ws_settings::register(f);
    commands_settings::register(f);
    login_env::register(f);
    daemon_run::register(f);
    backup::register(f);
    ws_bus::register(f);
    bus::register(f);
    bus_pin_alarm::register(f);
    profiles::register(f);
    projections::register(f);
    recovery::register(f);
    warnings::register(f);
    job_queue::register(f);
    f.step(Step::FenceHome, |d, _| async move {
        d.fence_home();
        Ok(())
    });
    f.step(Step::SetTerminalHooks, |d, _| async move {
        let hooks = pty_exit::TerminalHooks(Arc::downgrade(&d));
        d.backend.set_hooks(Arc::new(hooks));
        Ok(())
    });
    f.step(Step::ServeHttp, |d, _| async move {
        let http = websocket::bind(&d.ws_port, &d.harness_listeners.websocket).await?;
        if let Ok(address) = http.local_addr() {
            let _ = d.http_address.set(address);
        }
        websocket::serve(&d, http);
        Ok(())
    });
    f.step(Step::ServeDiagnostics, |d, _| async move {
        diagnostics::listen(&d).await;
        Ok(())
    });
    f.step(Step::BindSocket, |d, _| d.bind_socket());
    f.step(Step::ServeSocket, |d, _| d.serve_socket());
}

impl Daemon {
    /// Runs `tick` each time the interval has passed since the one before it ended, until the daemon stops.
    pub async fn every<F: Future<Output = ()> + Send>(
        &self,
        timer: &str,
        interval: Duration,
        tick: impl Fn() -> F + Send,
    ) {
        let mut timer = self.clock.new_timer(timer, interval);
        loop {
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                _ = timer.fired() => {}
            }
            tick().await;
            timer.reset(interval);
        }
    }

    /// `by_home_unit` when the systemd unit of the home started this process.
    pub async fn start(
        signal: &mut StartupSignal,
        by_home_unit: bool,
        harness_listeners: HarnessListeners,
    ) -> Result<Arc<Daemon>, StartError> {
        let root = PathBuf::from(config::data_dir());
        let log = files::run(move |fs| open_log(fs, &root)).await?;
        let started = Daemon::start_logging_to(log.clone(), by_home_unit, harness_listeners).await;
        match &started {
            Ok(d) => {
                d.started.store(true, Ordering::Release);
                if let Err(err) = signal.ready() {
                    #[expect(
                        clippy::print_stderr,
                        reason = "whoever started it waits for the signal that failed"
                    )]
                    {
                        eprintln!("daemon readiness signal error: {err}");
                    }
                }
                d.logf(&format!("daemon started: {}", d.home_build()));
            }
            Err(err) => {
                log.error(&format!("daemon start failed: {err}"));
                log.flush().await;
            }
        }
        started
    }

    async fn start_logging_to(
        log: Arc<Logger>,
        by_home_unit: bool,
        harness_listeners: HarnessListeners,
    ) -> Result<Arc<Daemon>, StartError> {
        let data_root = PathBuf::from(filepath::dir(&config::socket_path()));
        let (pid_file, pid_path) = acquire_pid_lock(by_home_unit, &log).await?;
        log.info(&format!(
            "Acquired PID lock (PID {}, file {})",
            std::process::id(),
            pid_path.display()
        ));
        let logs = log.clone();
        let logf: Logf = Arc::new(move |message| logs.info(&message));
        let (root, store_logf, run_logf) = (data_root.clone(), logf.clone(), logf.clone());
        let Opened {
            client_token,
            daemon_instance_id,
            store,
            home_name,
            enrollment,
        } = files::run(move |fs| Opened::open(fs, &root, store_logf)).await?;
        log.info(&format!(
            "enrollment: {} (daemon {daemon_instance_id})",
            enrollment.describe()
        ));
        let bus = bus::open(&store, logf.clone()).await;
        let documents = store.documents();
        let hosts = WorkerBackendConfig {
            data_root: data_root.to_string_lossy().into_owned(),
            daemon_instance_id: daemon_instance_id.clone(),
            binary_path: String::new(),
            logf,
            known_agent: |_| false,
        };
        let backend = WorkerBackend::new_shared_host(hosts)
            .await
            .map_err(|err| format!("start the shared PTY host: {err}"))?;
        if let Some(err) = backend.shared_candidate_error()
            && !backend.shared_artifact_ready()
        {
            log.info(&format!(
                "shared PTY host unavailable: {err}; new terminals cannot start"
            ));
        }
        log.info("using PTY backend: shared");
        let life = Lifetime::near(store.database());
        let transports = Lifetime::near(store.database());
        let ws_port = files::run(config::ws_port).await;
        let root = data_root.to_string_lossy().into_owned();
        let data_dir = root.clone();
        let routing_env = files::run(move |fs| spawn_routing_env(fs, &root)).await;
        let mut features = features::all();
        let d = Arc::new_cyclic(|d| Daemon {
            desktops_files: DesktopsFiles::new(
                d.clone(),
                &data_root,
                clock::process(),
                store.clone(),
            ),
            modules: Modules::new(d, &data_root, clock::process()),
            plugins: Plugins::new(d, clock::process(), &store),
            catalog: features
                .layer(d)
                .unwrap_or_else(|problems| panic!("{problems}")),
            features,
            home: Default::default(),
            role: Default::default(),
            enrollment: Mutex::new(enrollment),
            jobs: Default::default(),
            pin_episodes: Default::default(),
            warnings: Default::default(),
            data_root,
            data_dir: config::data_dir().into(),
            clock: clock::process(),
            life: life.clone(),
            secrets: Secrets::new(store.clone(), &daemon_instance_id),
            store,
            home_name,
            bus,
            documents,
            open_documents: Default::default(),
            listeners: Default::default(),
            backend,
            client_token,
            daemon_instance_id,
            started_at: clock::process().wall(),
            ws_port,
            http_address: OnceLock::new(),
            harness_listeners,
            debug_logging: log.debug_enabled(),
            hub: websocket::WsHub::default(),
            terminals: Default::default(),
            sessions: Sessions::new(HostParts {
                daemon: d.clone(),
                life: life.clone(),
                clock: clock::process(),
                log: log.clone(),
                data_dir: data_dir.clone(),
                socket: config::socket_path(),
                routing_env,
                registered: Arc::default(),
            }),
            monitors: Monitors::default(),
            asks: Asks::default(),
            conversations: Conversations::default(),
            phones: Phones::default(),
            crew: Crew::default(),
            chats: ChatAgents::new(life.clone(), clock::process()),
            repositories: Repositories::default(),
            delegation: Delegation::default(),
            login_env: login_env::LoginEnv::new(life.clone(), run_logf),
            run: OnceLock::new(),
            last_backup_at: Mutex::default(),
            agents: Agents::new(d.clone()),
            machines: Machines::new(&clock::process()),
            garden: Default::default(),
            snapshots: Snapshots::new(life),
            recovery: Mutex::new(recovery::Recovery::pending()),
            transports,
            unserved_socket: Mutex::default(),
            started: AtomicBool::new(false),
            log,
            pid_file,
        });
        let home = match d.run_start_steps().await {
            Ok(home) => home,
            Err(err) => {
                d.remove_unserved_socket().await;
                d.release_pid_lock();
                return Err(err.into());
            }
        };
        let (recovering, recovered) = (d.clone(), home.clone());
        d.go_held("startupRecovery", |_| async move {
            recovering.startup_recovery(recovered).await
        });
        if let Err(err) = d.run_steps(steps::AFTER_START, home.as_ref()).await {
            d.release_pid_lock();
            return Err(err.into());
        }
        Ok(d)
    }

    async fn remove_legacy_state_file(&self) {
        let path = PathBuf::from(config::state_path());
        let at = path.clone();
        let found = files::run(move |fs| {
            let found = fs.metadata(&at).is_ok();
            if found {
                let _ = fs.remove_file(&at);
            }
            found
        });
        if found.await {
            self.logf(&format!("Removed legacy state file: {}", path.display()));
        }
    }

    async fn run_start_steps(self: &Arc<Self>) -> Result<Option<attn_rt::CancelCtx>, String> {
        self.run_steps(steps::BEFORE_HOME, None).await?;
        self.start_home_role();
        let home = self.role.context();
        self.run_steps(steps::START, home.as_ref()).await?;
        Ok(home)
    }

    /// Before anyone hears that the start failed: whoever starts the next daemon at once would find this one still running.
    fn release_pid_lock(&self) {
        unsafe { libc::flock(self.pid_file.as_raw_fd(), libc::LOCK_UN) };
    }

    /// Whoever sees the socket takes the daemon for one that serves it.
    async fn remove_unserved_socket(&self) {
        let bound = self.unserved_socket.lock().take().is_some();
        if bound {
            let path = config::socket_path();
            files::run(move |fs| fs.remove_file(path)).await.ok();
        }
    }

    async fn bind_socket(self: Arc<Self>) -> Result<(), String> {
        let listener = socket::bind(config::socket_path().as_ref()).await?;
        *self.unserved_socket.lock() = Some(listener);
        Ok(())
    }

    async fn serve_socket(self: Arc<Self>) -> Result<(), String> {
        let Some(listener) = self.unserved_socket.lock().take() else {
            return Ok(());
        };
        socket::serve(&self, listener, &self.transports, Daemon::socket_limits());
        Ok(())
    }

    pub fn socket_limits() -> socket::Limits {
        socket::Limits {
            frame_bytes: attn_protocol::go_values::MAX_SOCKET_FRAME_BYTES as usize,
            write_after_stop: websocket::DEFAULT_WS_WRITE_TIMEOUT,
            on_admitted: || Box::pin(pausepoint::at(pausepoints::SOCKET_COMMAND_READ)),
        }
    }

    pub fn logf(&self, message: &str) {
        self.log.info(message);
    }

    pub fn home_build(&self) -> String {
        format!(
            "{} (source {}, protocol {})",
            buildinfo::get().version,
            buildinfo::get().source_fingerprint,
            attn_protocol::PROTOCOL_VERSION
        )
    }

    pub fn has_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }
}
