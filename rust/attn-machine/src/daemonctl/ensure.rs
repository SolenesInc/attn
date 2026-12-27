use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::process::Stdio;
use std::time::Duration;

use attn_foundation::{buildinfo, config, launchenv};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::process::Command;
use attn_rt::{CancelCtx, Clock, CtxError, files, golang, pausepoint, process};
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::Request;
use hyper::header::{CONNECTION, HOST};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::unix::pipe::Receiver;
use tokio::net::{TcpStream, UnixStream};
use tokio::sync::oneshot;

use super::stop_note::{remove_stop_note, write_stop_note};
use super::unit::{installed_home_unit, start_home_unit, stop_home_unit};
use super::{
    HARNESS_LIFELINE_FD_ENV, HARNESS_WS_LISTENER_FD_ENV, Locked, READY_FD_ENV, birth_env, environ,
    flock, is_gone, is_own_process_tree, kill, open_lock, pid_lock_available,
};
use crate::login_shell::{account_shell, read_login_shell_env};
use crate::run::start_error;

const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const STARTUP_TIMEOUT: Duration = Duration::from_mins(1);
// A tripwire for a daemon that stays silent. A resumed daemon answered within 397 ms under a CPU quota, and a healthy daemon on
// a loaded CI runner took 7 s to bring up a shell (run 42555759849).
const HEALTH_TIMEOUT: Duration = Duration::from_secs(15);
const SOCKET_TIMEOUT: Duration = Duration::from_millis(250);
const RETRY: Duration = Duration::from_millis(100);

pub const HEALTH_TIMER: &str = "daemonctl-health";

const FOUND_NO_LISTENER: &str = "ensure-found-no-listener";

const FIRST_HANDED_FD: RawFd = 3;
/// The readiness pipe, and a test's listener and lifeline.
const MOST_HANDED_FDS: RawFd = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EnsureResult {
    pub status: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub reason: &'static str,
}

const ALREADY_RUNNING: EnsureResult = EnsureResult {
    status: "already_running",
    reason: "",
};

/// A daemon's answer to /health.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Health {
    status: String,
    protocol: String,
    source_fingerprint: String,
    instance: String,
}

enum NotReady {
    /// The other daemon went away before it was ready.
    LockReleased,
    Failed(String),
}

impl From<String> for NotReady {
    fn from(why: String) -> NotReady {
        NotReady::Failed(why)
    }
}

/// Whether another daemon won the race to start.
type Contended = bool;

/// Makes sure that a daemon of this build runs: starts one, waits for one that starts, or replaces one of another build.
pub async fn ensure(
    clock: &Clock,
    ctx: &CancelCtx,
    binary_path: &str,
) -> Result<EnsureResult, String> {
    let (limited, _guard) = ctx.with_timeout(STARTUP_TIMEOUT);
    let ensured = Ensuring {
        clock,
        ctx: &limited,
        binary_path,
    };
    let result = ensured.run().await;
    let overdue = limited.err().is_some() && ctx.err().is_none();
    if result.is_ok() || !overdue {
        return result;
    }
    if matching_daemon_is_live(clock, &CancelCtx::background()).await {
        return Ok(ALREADY_RUNNING);
    }
    Err(format!(
        "daemon startup wait exceeded {}; inspect {}",
        golang::duration_string(STARTUP_TIMEOUT),
        config::log_path()
    ))
}

struct Ensuring<'a> {
    clock: &'a Clock,
    ctx: &'a CancelCtx,
    binary_path: &'a str,
}

impl Ensuring<'_> {
    async fn run(&self) -> Result<EnsureResult, String> {
        if self.binary_path.trim().is_empty() {
            return Err("missing binary path".into());
        }
        files::run(|fs| config::validate_daemon_isolation(fs, &config::socket_path())).await?;
        let _turn = ensure_lock(self.ctx).await?;

        if !socket_is_live().await {
            pausepoint::at(FOUND_NO_LISTENER).await;
            return self.start("started", "").await;
        }
        let health = match fetch_health(self.clock, self.ctx).await {
            Ok(health) => health,
            Err(err) => return Err(unanswered(&err).await),
        };
        if matches_current_binary(&health) {
            if !is_ready(&health) {
                match self.wait_for_matching_daemon().await {
                    Ok(()) => {}
                    Err(NotReady::LockReleased) => return self.start("started", "").await,
                    Err(NotReady::Failed(why)) => return Err(why),
                }
            }
            return Ok(ALREADY_RUNNING);
        }
        let reason = mismatch_reason(&health);
        stop_running_daemon(self.ctx, reason).await?;
        self.start("restarted", reason).await
    }

    async fn start(
        &self,
        status: &'static str,
        reason: &'static str,
    ) -> Result<EnsureResult, String> {
        if self.start_daemon().await? {
            return Ok(ALREADY_RUNNING);
        }
        Ok(EnsureResult { status, reason })
    }

    async fn start_daemon(&self) -> Result<Contended, String> {
        if let Some(unit) = installed_home_unit().await {
            start_home_unit(self.ctx, &unit).await?;
            loop {
                match self.wait_for_matching_daemon().await {
                    Ok(()) => return Ok(false),
                    Err(NotReady::Failed(why)) => return Err(why),
                    Err(NotReady::LockReleased) => {}
                }
                let waited = self.ctx.wait(tokio::time::sleep(RETRY)).await;
                waited.map_err(|ended| format!("wait for {unit} to start the daemon: {ended}"))?;
            }
        }
        loop {
            let ready = spawn_daemon(self.binary_path).await?;
            match self.wait_for_spawned_daemon(ready).await {
                Ok(contended) => return Ok(contended),
                Err(NotReady::Failed(why)) => return Err(why),
                Err(NotReady::LockReleased) => {
                    if matching_daemon_is_live(self.clock, self.ctx).await {
                        return Ok(true);
                    }
                }
            }
        }
    }

    async fn wait_for_spawned_daemon(&self, ready: Receiver) -> Result<Contended, NotReady> {
        let mut line = Vec::new();
        let mut ready = BufReader::new(ready);
        let read = self.ctx.wait(ready.read_until(b'\n', &mut line)).await;
        let read = read.map_err(|ended| format!("wait for daemon readiness: {ended}"))?;
        read.map_err(|err| os_error(&err))?;
        let line = String::from_utf8_lossy(&line);
        let Some(said) = line.strip_suffix('\n') else {
            return Err(NotReady::Failed("EOF".into()));
        };
        if said == "ready" {
            return Ok(false);
        }
        if said == "already-running" {
            self.wait_for_matching_daemon().await?;
            return Ok(true);
        }
        Err(NotReady::Failed(match said.strip_prefix("error:") {
            Some(why) => format!("daemon startup failed: {why}"),
            None => "daemon exited before signaling readiness".into(),
        }))
    }

    async fn wait_for_matching_daemon(&self) -> Result<(), NotReady> {
        loop {
            match fetch_health(self.clock, self.ctx).await {
                Ok(health) => {
                    if !matches_current_binary(&health) {
                        let why = "competing daemon does not match current binary";
                        return Err(NotReady::Failed(why.into()));
                    }
                    if is_ready(&health) {
                        if socket_is_live().await {
                            return Ok(());
                        }
                        let why = "competing daemon is missing its Unix listener";
                        return Err(NotReady::Failed(why.into()));
                    }
                }
                Err(_) => {
                    if files::run(pid_lock_available).await? {
                        return Err(NotReady::LockReleased);
                    }
                }
            }
            let waited = self.ctx.wait(tokio::time::sleep(RETRY)).await;
            waited.map_err(|ended| format!("wait for competing daemon readiness: {ended}"))?;
        }
    }
}

async fn unanswered(err: &str) -> String {
    let said = files::run(|fs| {
        let path = config::pid_path();
        fs.read(&path)
            .map_err(|err| PathError::new("open", &path, err))
    });
    let pid = match said.await {
        Ok(said) => String::from_utf8_lossy(&said).trim().to_string(),
        Err(err) => format!("unavailable ({err})"),
    };
    let command = match &config::instance_label()[..] {
        "default" => "attn".to_string(),
        instance => format!("ATTN_INSTANCE={instance} attn"),
    };
    let limit = golang::duration_string(HEALTH_TIMEOUT);
    format!(
        "daemon pid {pid} did not answer health (health_timeout={limit}); left running; retry, or restart with `{command} daemon stop` then `{command} daemon ensure` in the same environment: {err}"
    )
}

/// One ensure at a time. The wait has a thread of its own, because only the lock's holder ends it. When the caller stops
/// waiting, the thread lets go of the lock as soon as it has it.
#[allow(clippy::disallowed_methods)]
async fn ensure_lock(ctx: &CancelCtx) -> Result<Locked, String> {
    let file = files::run(|fs| {
        let path = format!("{}.ensure", config::pid_path());
        filepath::mkdir_all(fs, &filepath::dir(&path), 0o700)
            .map_err(|err| format!("create daemon data directory: {err}"))?;
        open_lock(fs, &path).map_err(|err| format!("open daemon ensure lock: {err}"))
    })
    .await?;
    let (hand_over, locked) = oneshot::channel();
    let waiting = move || {
        let locked = flock(&file, libc::LOCK_EX).map(|()| Locked(file));
        let _ = hand_over.send(locked);
    };
    let thread = std::thread::Builder::new().name("ensure-lock".into());
    let failed = |err: &std::io::Error| format!("acquire daemon ensure lock: {}", os_error(err));
    thread.spawn(waiting).map_err(|err| failed(&err))?;
    match ctx.wait(locked).await {
        Err(ended) => Err(ended.to_string()),
        Ok(Ok(locked)) => locked.map_err(|err| failed(&err)),
        Ok(Err(gone)) => Err(format!("acquire daemon ensure lock: {gone}")),
    }
}

fn matches_current_binary(health: &Health) -> bool {
    if !matches_instance(health) {
        return false;
    }
    match fingerprint(&buildinfo::get().source_fingerprint) {
        "" => health.protocol.trim() == attn_protocol::PROTOCOL_VERSION,
        current => fingerprint(&health.source_fingerprint) == current,
    }
}

fn is_ready(health: &Health) -> bool {
    health.status.trim() == "ok"
}

fn matches_instance(health: &Health) -> bool {
    let reported = match health.instance.trim() {
        "" => "default",
        reported => reported,
    };
    reported == config::instance_label()
}

fn mismatch_reason(health: &Health) -> &'static str {
    if !matches_instance(health) {
        "instance_mismatch"
    } else if fingerprint(&buildinfo::get().source_fingerprint).is_empty() {
        "protocol_mismatch"
    } else if fingerprint(&health.source_fingerprint).is_empty() {
        "source_fingerprint_missing"
    } else {
        "source_fingerprint_mismatch"
    }
}

fn fingerprint(value: &str) -> &str {
    match value.trim() {
        "unknown" => "",
        value => value,
    }
}

fn duplicate(fd: RawFd, at_least: RawFd) -> std::io::Result<OwnedFd> {
    match unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, at_least) } {
        -1 => Err(std::io::Error::last_os_error()),
        fd => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
    }
}

/// Descriptors for a child, the first of them at 3. They wait above the numbers that the child gets, so that none is
/// overwritten before it is in place.
struct Handed {
    files: Vec<OwnedFd>,
}

impl Handed {
    fn new(first: &File) -> std::io::Result<Handed> {
        let mut handed = Handed { files: Vec::new() };
        handed.add(first.as_raw_fd())?;
        Ok(handed)
    }

    /// Returns the number that the child finds it at.
    fn add(&mut self, fd: RawFd) -> std::io::Result<RawFd> {
        let above = FIRST_HANDED_FD + MOST_HANDED_FDS;
        self.files.push(duplicate(fd, above)?);
        Ok(FIRST_HANDED_FD + self.files.len() as RawFd - 1)
    }

    /// The command owns them from now on, so they stay open until it has run, however late that is.
    fn give_to(self, command: &mut Command) {
        command.hands_over(self.files.len() as RawFd);
        let into_place = move || {
            let handed = &self;
            for (fd, at) in handed.files.iter().zip(FIRST_HANDED_FD..) {
                if unsafe { libc::dup2(fd.as_raw_fd(), at) } == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        };
        unsafe { command.pre_exec(into_place) };
    }
}

/// An agent's shell has a SHELL and a PATH of its own. They are not the user's, and a daemon gives its own to every terminal.
async fn with_the_login_of_the_account(mut env: Vec<String>) -> Vec<String> {
    let shell = files::outside(|fs| account_shell(fs)).await;
    if shell.is_empty() {
        return env;
    }
    env.retain(|entry| !entry.starts_with("SHELL=") && !entry.starts_with("PATH="));
    env.push(format!("SHELL={shell}"));
    let login = read_login_shell_env(&CancelCtx::background(), &shell, &env).await;
    let path = match &login {
        Ok(login) => launchenv::lookup(login, "PATH").to_string(),
        Err(err) => {
            eprintln!(
                "attn daemon ensure: {shell} did not say its PATH, so the daemon takes the one of this shell: {err}"
            );
            String::new()
        }
    };
    let path = if path.is_empty() {
        config::env("PATH")
    } else {
        path
    };
    env.push(format!("PATH={path}"));
    env
}

/// Starts a daemon in a session of its own. It says on the pipe how its start went.
async fn spawn_daemon(binary_path: &str) -> Result<Receiver, String> {
    let piped = std::io::pipe().and_then(|(reader, writer)| {
        let writer = File::from(OwnedFd::from(writer));
        Ok((
            Receiver::from_owned_fd(reader.into())?,
            Handed::new(&writer)?,
        ))
    });
    let (ready, mut handed) =
        piped.map_err(|err| format!("create daemon readiness pipe: {}", os_error(&err)))?;
    let binary = binary_path.to_string();
    let wrapper = files::run(move |fs| launchenv::attn_beside(fs, &binary)).await;
    let mut env = birth_env(&environ());
    if files::run(config::is_in_a_session_of_this_home).await {
        env = with_the_login_of_the_account(env).await;
    }
    env.push(format!("ATTN_WRAPPER_PATH={wrapper}"));
    env.push(format!("{READY_FD_ENV}={FIRST_HANDED_FD}"));
    for name in [HARNESS_WS_LISTENER_FD_ENV, HARNESS_LIFELINE_FD_ENV] {
        let raw = config::env(name);
        if raw.is_empty() {
            continue;
        }
        if config::env("ATTN_HARNESS_DATA_DIR").is_empty() {
            return Err(format!("{name} requires ATTN_HARNESS_DATA_DIR"));
        }
        let fd: RawFd = raw
            .parse()
            .map_err(|err| format!("invalid {name} {}: {err}", golang::quote(&raw)))?;
        let at = handed
            .add(fd)
            .map_err(|err| format!("duplicate {name}: {}", os_error(&err)))?;
        env.push(format!("{name}={at}"));
    }
    let mut command = attn_rt::process::command(binary_path);
    command.arg("daemon").env_clear();
    command.envs(env.iter().filter_map(|entry| entry.split_once('=')));
    command.stdin(Stdio::null());
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let own_session = || match unsafe { libc::setsid() } {
        -1 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    };
    unsafe { command.pre_exec(own_session) };
    handed.give_to(&mut command);
    process::spawn(STARTUP_TIMEOUT, command)
        .await
        .map_err(|err| format!("start daemon: {}", start_error(binary_path, &err)))?;
    Ok(ready)
}

async fn matching_daemon_is_live(clock: &Clock, ctx: &CancelCtx) -> bool {
    if !socket_is_live().await {
        return false;
    }
    let health = fetch_health(clock, ctx).await;
    health.is_ok_and(|health| matches_current_binary(&health) && is_ready(&health))
        && socket_is_live().await
}

async fn stop_running_daemon(ctx: &CancelCtx, reason: &'static str) -> Result<(), String> {
    let pid_path = config::pid_path();
    let at = pid_path.clone();
    let said = files::run(move |fs| {
        fs.read(&at).map_err(|err| {
            let err = PathError::new("open", &at, err);
            format!("read daemon pid file: {err}")
        })
    })
    .await?;
    let said = String::from_utf8_lossy(&said);
    let said = said.trim();
    if said.is_empty() {
        return Err("daemon pid file is empty".into());
    }
    let pid: Option<i32> = said.parse().ok().filter(|pid| *pid > 0);
    let pid = pid.ok_or_else(|| {
        let said = golang::quote(said);
        format!("parse daemon pid {said}: invalid integer")
    })?;
    if is_own_process_tree(pid) {
        return Err(format!(
            "refusing to stop daemon pid {pid} because it matches the current process tree"
        ));
    }
    let at = pid_path.clone();
    if let Err(err) = files::run(move |fs| write_stop_note(fs, &at, pid, reason)).await {
        eprintln!(
            "attn daemon ensure: {err}; the next daemon start will record this replacement as an unexpected exit"
        );
    }
    let unit = installed_home_unit().await;
    if let Some(unit) = &unit {
        stop_home_unit(unit).await?;
    }
    let asked = kill(pid, libc::SIGTERM);
    if is_gone(&asked) {
        if unit.is_none() {
            files::run(move |fs| remove_stop_note(fs, &pid_path)).await?;
        }
    } else {
        asked.map_err(|err| format!("stop daemon pid {pid}: {}", os_error(&err)))?;
    }
    let (limited, _guard) = ctx.with_timeout(STOP_TIMEOUT);
    while !files::run(pid_lock_available).await? {
        let waited = limited.wait(tokio::time::sleep(RETRY)).await;
        waited
            .map_err(|_| format!("timed out waiting for daemon pid {pid} to release its lock"))?;
    }
    Ok(())
}

async fn fetch_health(clock: &Clock, ctx: &CancelCtx) -> Result<Health, String> {
    let host = match config::ws_bind_address().trim() {
        "" | "0.0.0.0" => "127.0.0.1".to_string(),
        host => host.to_string(),
    };
    let port = files::run(config::ws_port).await;
    let address = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let (limited, _guard) = clock.with_timeout(ctx, HEALTH_TIMER, HEALTH_TIMEOUT);
    let answered = limited.wait(ask_health(&address)).await;
    answered.unwrap_or_else(|ended| {
        if ended == CtxError::DeadlineExceeded && ctx.err().is_none() {
            let limit = golang::duration_string(HEALTH_TIMEOUT);
            return Err(format!("no health answer within {limit}"));
        }
        Err(format!("Get \"http://{address}/health\": {ended}"))
    })
}

async fn ask_health(address: &str) -> Result<Health, String> {
    let failed = |err: String| format!("Get \"http://{address}/health\": {err}");
    let conn = TcpStream::connect(address).await.map_err(|err| {
        let err = os_error(&err);
        failed(format!("dial tcp {address}: connect: {err}"))
    })?;
    let handshake = hyper::client::conn::http1::handshake(TokioIo::new(conn)).await;
    let (mut sender, conn) = handshake.map_err(|err| failed(err.to_string()))?;
    let request = Request::get("/health")
        .header(HOST, address)
        .header(CONNECTION, "close")
        .body(Empty::<Bytes>::new())
        .map_err(|err| failed(err.to_string()))?;
    let asking = async move {
        let response = sender.send_request(request).await?;
        let status = response.status();
        let body = response.into_body().collect().await?.to_bytes();
        Ok::<_, hyper::Error>((status, body))
    };
    let (answered, _) = tokio::join!(asking, conn);
    let (status, body) = answered.map_err(|err| failed(err.to_string()))?;
    if status != hyper::StatusCode::OK {
        return Err(format!("health status {}", status.as_u16()));
    }
    serde_json::from_str(&golang::tolerant_json(&body)).map_err(|err| err.to_string())
}

/// Whether something accepts connections on the daemon's socket.
async fn socket_is_live() -> bool {
    let path = config::socket_path();
    if path.trim().is_empty() {
        return false;
    }
    let connected = tokio::time::timeout(SOCKET_TIMEOUT, UnixStream::connect(path)).await;
    matches!(connected, Ok(Ok(_)))
}
