mod awaited;
mod backup;
pub mod bus;
mod bus_pin_alarm;
mod command_scope;
mod commands;
mod commands_settings;
mod daemon_run;
mod desktop_audio_settings;
mod diagnostics;
mod enrollment;
mod facts;
pub mod features;
mod home_role;
mod job_queue;
mod legacy_task_import;
pub mod login_env;
mod machine_names;
mod machine_path;
mod machine_setting_keys;
mod migration_failure;
mod prelude;
mod profile_action;
mod profiles;
mod projections;
mod pty_exit;
mod pty_settings;
pub mod recovery;
mod route;
mod run_command;
mod settings_list;
mod settings_registry;
pub mod steps;
mod warnings;
mod websocket;
mod ws_bus;
mod ws_hello;
mod ws_settings;

use std::fs::{File, OpenOptions};
use std::io::{Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use attn_foundation::logging::Logger;
use attn_foundation::{buildinfo, config};
use attn_network::enrollment::{Status, ensure_daemon_id};
use attn_rt::bus::Logf;
use attn_rt::files::Fs;
use attn_rt::{clock, files, golang, pausepoint, socket};
use attn_store::Store;

use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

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
async fn lock_pid_file(
    path: &Path,
    mut file: File,
    by_home_unit: bool,
    log: &Logger,
) -> Result<File, StartError> {
    let mut release = None;
    let mut left_by = None;
    let mut waited_from: Option<attn_rt::realtime::Stopwatch> = None;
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
        waited_from.get_or_insert_with(attn_rt::realtime::stopwatch);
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
            () = attn_rt::realtime::io_sleep(PID_FILE_REREAD) => {}
        }
    }
}

pub async fn acquire_pid_lock(
    by_home_unit: bool,
    log: &Logger,
) -> Result<(File, PathBuf), StartError> {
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
pub struct Opened {
    pub client_token: String,
    pub daemon_instance_id: String,
    pub store: Store,
    pub home_name: String,
    pub enrollment: Status,
}

impl Opened {
    pub fn open(fs: &Fs, data_root: &Path, logf: Logf) -> Result<Opened, StartError> {
        let root = data_root.to_string_lossy();
        let client_token = config::ensure_client_token(fs, &root)
            .map_err(|err| format!("ensure client token: {err}"))?;
        let daemon_instance_id = ensure_daemon_id(fs, &root)
            .map_err(|err| format!("ensure daemon instance id: {err}"))?;
        attnd_base::home::home_move::start::settle_home_move_at_start(
            fs,
            data_root,
            &daemon_instance_id,
            &logf,
        )?;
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

pub fn open_log(fs: &Fs, data_root: &Path) -> Result<Arc<Logger>, String> {
    fs.create_dir_all(data_root, 0o700)
        .map_err(|err| format!("create data directory {}: {err}", data_root.display()))?;
    Logger::open(fs, &config::log_path())
        .map(Arc::new)
        .map_err(|err| format!("open the log: {err}"))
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
        let closed = d.store.said().close().await;
        closed.map_err(|err| err.to_string())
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

#[methods]
impl Daemon {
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
            write_after_stop: attnd_base::daemon::websocket::DEFAULT_WS_WRITE_TIMEOUT,
            on_admitted: || Box::pin(pausepoint::at(pausepoints::SOCKET_COMMAND_READ)),
        }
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

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::daemon::DaemonInterfaceTable =
    attnd_api::provide_daemon!();

/// What the socket of the daemon asks of its features.
pub const SOCKET: attnd_state::interfaces::socket::SocketInterfaceTable =
    attnd_state::provide_socket!();
