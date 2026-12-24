//! The processes that run agents, which outlive the daemon: starting them, and talking to them.

mod host;
mod reap;

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use attn_machine::run::start_error;
use attn_machine::supervise::exit_of;
use attn_rt::files::Fs;
use attn_rt::golang::filepath::{base, dir, join, mkdir_all};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{duration_string, quote};
use attn_rt::{CancelCtx, CtxError, Lifetime, files, process, random};
use serde::{Deserialize, Serialize};
use tokio::process::Child;
use tokio::sync::Mutex;

use crate::conn::ConnError;
use crate::process::alive;
use crate::ptyhost::{
    Artifact, HostRegistry, read_host_registry, socket_path_in, validate_socket_path_in,
};
use crate::ptyworker::RpcError;
use crate::records::{self, ReadError, files_in, is_json};

pub use host::{Finish, Host, Info, Watch};
pub use reap::{reap_data_dir, running_host_pids};

pub const FLAG: &str = "--harness-host";

const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const READY_TIMEOUT: Duration = Duration::from_secs(45);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The process of the host has ended.
    Gone,
    Refused(RpcError),
    Ended(CtxError),
    Failed(String),
}

impl Error {
    fn refused_with(&self, code: &str) -> bool {
        matches!(self, Error::Refused(why) if why.code == code)
    }

    pub fn is_agent_not_found(&self) -> bool {
        self.refused_with("agent_not_found")
    }

    pub fn is_agent_stopping(&self) -> bool {
        self.refused_with("agent_stopping")
    }

    fn is_shutting_down(&self) -> bool {
        self.refused_with("shutting_down")
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Gone => to.write_str("harness host is gone"),
            Error::Refused(why) => write!(to, "harness host: {}: {}", why.code, why.message),
            Error::Ended(why) => why.fmt(to),
            Error::Failed(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<ConnError> for Error {
    fn from(err: ConnError) -> Error {
        Error::Failed(err.to_string())
    }
}

impl From<String> for Error {
    fn from(why: String) -> Error {
        Error::Failed(why)
    }
}

pub fn root(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[data_root, "harness-hosts", daemon_instance_id])
}

pub fn agent_dir(data_root: &str, daemon_instance_id: &str, agent: &str) -> String {
    join(&[&root(data_root, daemon_instance_id), "agents", agent])
}

pub fn journal_path(agent_dir: &str) -> String {
    join(&[agent_dir, "journal"])
}

pub fn exit_path(agent_dir: &str) -> String {
    join(&[agent_dir, "exit"])
}

fn hosts_dir(root: &str) -> String {
    join(&[root, "hosts"])
}

fn socket_dir(root: &str) -> String {
    join(&[root, "sock"])
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub data_root: String,
    pub daemon_instance_id: String,
    pub artifact: Artifact,
}

impl Config {
    fn root(&self) -> String {
        root(&self.data_root, &self.daemon_instance_id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Agent {
    pub id: String,
    pub argv: Vec<String>,
    pub env: Vec<String>,
    pub cwd: String,
}

/// How an agent ended, which its host writes before it forgets the agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exit {
    pub code: i32,
    pub stderr: String,
}

pub fn read_exit(fs: &Fs, agent_dir: &str) -> Result<Exit, ReadError> {
    records::read(fs, &exit_path(agent_dir))
}

/// The hosts of one daemon. New agents go to a host of the daemon's own build; the others keep the agents they have.
pub struct Hosts {
    cfg: Arc<Config>,
    life: Lifetime,
    /// Held while a host starts, so that two agents never start two hosts.
    open: Mutex<HashMap<String, Arc<Host>>>,
}

impl Hosts {
    pub fn new(cfg: Config, life: Lifetime) -> Hosts {
        Hosts {
            cfg: Arc::new(cfg),
            life,
            open: Mutex::default(),
        }
    }

    /// Starts the agent, or finds it running, and returns its host and its process id.
    pub async fn start(&self, ctx: &CancelCtx, agent: &Agent) -> Result<(Arc<Host>, i32), Error> {
        let host = self.ensure(ctx).await?;
        match host.start(ctx, agent).await {
            Ok(pid) => return Ok((host, pid)),
            Err(err) if !(err.is_shutting_down() || err == Error::Gone) => return Err(err),
            Err(_) => self.forget(&host).await,
        }
        let host = self.ensure(ctx).await?;
        let pid = host.start(ctx, agent).await?;
        Ok((host, pid))
    }

    /// A host that an agent was started on. One whose record is gone answers every call with `Error::Gone`.
    pub async fn find(&self, incarnation: &str) -> Result<Arc<Host>, Error> {
        let mut open = self.open.lock().await;
        if let Some(host) = open.get(incarnation) {
            return Ok(host.clone());
        }
        if incarnation.is_empty() || base(incarnation) != incarnation {
            let name = quote(incarnation);
            return Err(format!("invalid harness host incarnation {name}").into());
        }
        let path = self.registry_path(incarnation);
        match files::run(move |fs| read_host_registry(fs, &path)).await {
            Ok(entry) => self.adopt(&mut open, incarnation, entry),
            Err(err) if err.is_missing() => Ok(self.host(incarnation, HostRegistry::default())),
            Err(err) => Err(err.to_string().into()),
        }
    }

    /// Ends every watch. The hosts and their agents go on.
    pub async fn close(&self) {
        let open = std::mem::take(&mut *self.open.lock().await);
        for host in open.values() {
            host.close();
        }
    }

    fn registry_path(&self, incarnation: &str) -> String {
        let name = format!("{incarnation}.json");
        join(&[&hosts_dir(&self.cfg.root()), &name])
    }

    async fn forget(&self, host: &Arc<Host>) {
        let mut open = self.open.lock().await;
        let known = open.get(host.incarnation());
        if known.is_some_and(|known| Arc::ptr_eq(known, host)) {
            open.remove(host.incarnation());
        }
        drop(open);
        host.close();
    }

    /// A host of the daemon's own build that answers.
    async fn ensure(&self, ctx: &CancelCtx) -> Result<Arc<Host>, Error> {
        let mut open = self.open.lock().await;
        let hosts = hosts_dir(&self.cfg.root());
        for path in files::run(move |fs| files_in(fs, &hosts, is_json)).await {
            let read = path.clone();
            let entry = match files::run(move |fs| read_host_registry(fs, &read)).await {
                Ok(entry) if entry.artifact_id == self.cfg.artifact.id => entry,
                _ => continue,
            };
            let incarnation = incarnation_of(&path);
            let (pid, socket) = (entry.host_pid, entry.socket_path.clone());
            let Ok(host) = self.adopt(&mut open, incarnation, entry) else {
                continue;
            };
            if !alive(pid).await {
                open.remove(incarnation);
                files::run(move |fs| {
                    let _ = fs.remove_file(&path);
                    let _ = fs.remove_file(&socket);
                })
                .await;
                continue;
            }
            if host.info(ctx).await.is_ok() {
                return Ok(host);
            }
        }
        self.start_host(ctx, &mut open).await
    }

    fn host(&self, incarnation: &str, entry: HostRegistry) -> Arc<Host> {
        Host::new(self.cfg.clone(), self.life.clone(), incarnation, entry)
    }

    fn adopt(
        &self,
        open: &mut HashMap<String, Arc<Host>>,
        incarnation: &str,
        entry: HostRegistry,
    ) -> Result<Arc<Host>, Error> {
        if let Some(host) = open.get(incarnation) {
            return Ok(host.clone());
        }
        if entry.daemon_instance_id != self.cfg.daemon_instance_id {
            let why = "harness host registry names another daemon";
            return Err(why.to_string().into());
        }
        validate_socket_path_in(&socket_dir(&self.cfg.root()), &entry.socket_path)?;
        let host = self.host(incarnation, entry);
        open.insert(incarnation.into(), host.clone());
        Ok(host)
    }

    async fn start_host(
        &self,
        ctx: &CancelCtx,
        open: &mut HashMap<String, Arc<Host>>,
    ) -> Result<Arc<Host>, Error> {
        let root = self.cfg.root();
        let incarnation = random::hex(8);
        let socket_path = socket_path_in(&socket_dir(&root), &incarnation)?;
        let registry_path = self.registry_path(&incarnation);
        let token = random::hex(32);
        let log_path = join(&[&root, "log", "host.log"]);
        let opened = log_path.clone();
        let (out, err) = files::run(move |fs| open_log(fs, &opened)).await?;

        let program = &self.cfg.artifact.path;
        let mut command = process::command(program);
        command
            .arg(FLAG)
            .args(["--daemon-instance-id", &self.cfg.daemon_instance_id])
            .args(["--generation", &self.cfg.artifact.id])
            .args(["--socket-path", &socket_path])
            .args(["--host-registry-path", &registry_path])
            .args(["--control-token", &token])
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        let started = process::spawn(READY_TIMEOUT, command).await;
        let child =
            started.map_err(|err| format!("start harness host: {}", start_error(program, &err)))?;
        let mut starting = Starting(Some(child));
        let entry = starting
            .ready(ctx, &registry_path, &token, &log_path)
            .await?;
        let host = self.adopt(open, &incarnation, entry)?;
        starting.leave_running(&self.life);
        Ok(host)
    }
}

fn incarnation_of(path: &str) -> &str {
    let name = base(path);
    name.strip_suffix(".json").unwrap_or(name)
}

/// The log once for each of the streams that the host writes.
fn open_log(fs: &Fs, path: &str) -> Result<(File, File), Error> {
    mkdir_all(fs, &dir(path), 0o700).map_err(|err| err.to_string())?;
    let mut how = OpenOptions::new();
    how.create(true).append(true).mode(0o600);
    let opened = fs.open(&how, path);
    let both = opened.and_then(|log| Ok((log.try_clone()?, log)));
    both.map_err(|err| {
        let why = PathError::new("open", path, err);
        format!("open harness host log: {why}").into()
    })
}

/// A host that is not ready. Dropping it asks the host to end.
struct Starting(Option<Child>);

impl Drop for Starting {
    fn drop(&mut self) {
        let pid = self.0.as_ref().and_then(Child::id);
        if let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) {
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
}

impl Starting {
    async fn ready(
        &mut self,
        ctx: &CancelCtx,
        registry_path: &str,
        token: &str,
        log_path: &str,
    ) -> Result<HostRegistry, Error> {
        let Some(child) = &mut self.0 else {
            return Err(Error::Gone);
        };
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let mut deadline = std::pin::pin!(tokio::time::sleep(READY_TIMEOUT));
        loop {
            let read = registry_path.to_string();
            if let Ok(entry) = files::run(move |fs| read_host_registry(fs, &read)).await
                && Some(entry.host_pid) == pid
                && entry.control_token == token
            {
                return Ok(entry);
            }
            tokio::select! {
                biased;
                why = ctx.done() => return Err(Error::Ended(why)),
                ended = child.wait() => {
                    let why = exit_of(&ended).error;
                    let why = if why.is_empty() { "<nil>" } else { &why };
                    return Err(format!("harness host exited before it was ready ({why}); see {log_path}").into());
                }
                () = &mut deadline => {
                    let waited = duration_string(READY_TIMEOUT);
                    return Err(format!("harness host was not ready after {waited}; see {log_path}").into());
                }
                () = tokio::time::sleep(READY_POLL_INTERVAL) => {}
            }
        }
    }

    /// The host outlives the daemon. While the daemon runs, it collects the host when that ends.
    fn leave_running(mut self, life: &Lifetime) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let stopped = life.done().clone();
        life.go("harness-host-exit", async move {
            tokio::select! {
                _ = child.wait() => {}
                () = stopped.cancelled() => {}
            }
        });
    }
}
