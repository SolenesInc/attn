use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_rt::{CancelCtx, Lifetime};
use parking_lot::Mutex;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::RawValue;
use tokio::sync::Notify;
use tokio::time::{Instant, timeout_at};
use tokio_util::sync::CancellationToken;

use super::{Agent, CALL_TIMEOUT, Config, EXIT_POLL, Error, agent_dir};
use crate::conn::Conn;
use crate::process::{alive, gone_within};
use crate::ptyhost::HostRegistry;
use crate::ptyworker::{HelloParams, METHOD_HELLO, RpcError};

const RPC_MAJOR: i32 = 1;
const RPC_MINOR: i32 = 1;

/// One process that runs agents. Each call has a connection of its own, and all watches share one.
pub struct Host {
    cfg: Arc<Config>,
    life: Lifetime,
    incarnation: String,
    entry: HostRegistry,
    /// Held while the connection of the watches opens, so that there is one.
    opening: tokio::sync::Mutex<()>,
    watching: Arc<Mutex<Watching>>,
}

#[derive(Default)]
struct Watching {
    stream: Option<Stream>,
    watchers: HashMap<String, Vec<Arc<Notify>>>,
    opened: u64,
}

/// The connection that the watches share.
#[derive(Clone)]
struct Stream {
    number: u64,
    close: CancellationToken,
    lost: CancellationToken,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub host_pid: i32,
}

/// How long an agent gets after the end of its input until SIGTERM, and from there until SIGKILL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finish {
    pub grace: Duration,
    pub kill: Duration,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Started {
    pid: i32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Written {
    passed: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Event {
    r#type: String,
    agent: String,
}

impl Host {
    pub(super) fn new(
        cfg: Arc<Config>,
        life: Lifetime,
        incarnation: &str,
        entry: HostRegistry,
    ) -> Arc<Host> {
        Arc::new(Host {
            cfg,
            life,
            incarnation: incarnation.into(),
            entry,
            opening: tokio::sync::Mutex::default(),
            watching: Arc::default(),
        })
    }

    pub fn incarnation(&self) -> &str {
        &self.incarnation
    }

    pub fn pid(&self) -> i32 {
        self.entry.host_pid
    }

    pub fn agent_dir(&self, agent: &str) -> String {
        agent_dir(&self.cfg.data_root, &self.cfg.daemon_instance_id, agent)
    }

    pub async fn alive(&self) -> bool {
        alive(self.entry.host_pid).await
    }

    pub async fn info(&self, ctx: &CancelCtx) -> Result<Info, Error> {
        let info: Info = self.call(ctx, "host_info", &json!({})).await?;
        if info.host_pid != self.entry.host_pid {
            let why = "harness host PID does not match its registry";
            return Err(why.to_string().into());
        }
        Ok(info)
    }

    pub(super) async fn start(&self, ctx: &CancelCtx, agent: &Agent) -> Result<i32, Error> {
        let params = json!({
            "agent": agent.id,
            "dir": self.agent_dir(&agent.id),
            "argv": agent.argv,
            "env": agent.env,
            "cwd": agent.cwd,
        });
        let started: Started = self.call(ctx, "start", &params).await?;
        Ok(started.pid)
    }

    /// Passes a line to the agent's input. False when the host has passed a line of this number before.
    pub async fn write(
        &self,
        ctx: &CancelCtx,
        agent: &str,
        seq: i64,
        line: &str,
    ) -> Result<bool, Error> {
        let params = json!({"agent": agent, "seq": seq, "line": line});
        let written: Written = self.call(ctx, "write", &params).await?;
        Ok(written.passed)
    }

    /// Has the journal hold all that the agent wrote before the call. A host that is gone, or has forgotten the agent, has
    /// journaled it already. A host of an older build does not know the call, and journals it on its own time.
    pub async fn read_output(&self, ctx: &CancelCtx, agent: &str) -> Result<(), Error> {
        let params = json!({"agent": agent});
        match self.tell(ctx, "read_output", &params).await {
            Err(Error::Gone) => Ok(()),
            Err(err) if err.is_agent_not_found() || err.is_unknown_call() => Ok(()),
            read => read,
        }
    }

    pub async fn stop(&self, ctx: &CancelCtx, agent: &str) -> Result<(), Error> {
        self.tell(ctx, "stop", &json!({"agent": agent})).await
    }

    /// Stops the agent and has the host remove the agent's folder once the agent ended.
    pub async fn discard(&self, ctx: &CancelCtx, agent: &str) -> Result<(), Error> {
        self.tell(ctx, "stop", &json!({"agent": agent, "discard": true}))
            .await
    }

    /// Ends the agent's input, then the agent, then what it started.
    pub async fn finish(&self, ctx: &CancelCtx, agent: &str, how: Finish) -> Result<(), Error> {
        let (grace, kill) = (how.grace.as_millis(), how.kill.as_millis());
        let params = json!({"agent": agent, "grace_ms": grace as i64, "kill_ms": kill as i64});
        self.tell(ctx, "finish", &params).await
    }

    pub async fn shutdown(&self, ctx: &CancelCtx) -> Result<(), Error> {
        self.tell(ctx, "shutdown", &json!({})).await
    }

    async fn tell(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<(), Error> {
        let IgnoredAny = self.call(ctx, method, params).await?;
        Ok(())
    }

    async fn call<T: DeserializeOwned>(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<T, Error> {
        let answer = async { self.dial(ctx).await?.call(ctx, method, params).await };
        self.or_gone(ctx, answer.await).await
    }

    /// The answer, or `Error::Gone` in place of an error that comes from the end of the host. The sockets of a process close
    /// before the process has ended.
    async fn or_gone<T>(&self, ctx: &CancelCtx, answer: Result<T, Error>) -> Result<T, Error> {
        let ends = gone_within(self.entry.host_pid, CALL_TIMEOUT, EXIT_POLL);
        let gone = match &answer {
            Err(Error::Broken(_)) => ctx.wait(ends).await.unwrap_or(false),
            Err(Error::Failed(_) | Error::Ended(_)) => !self.alive().await,
            _ => false,
        };
        if gone { Err(Error::Gone) } else { answer }
    }

    async fn dial(&self, ctx: &CancelCtx) -> Result<RpcConn, Error> {
        let (limited, _limit) = ctx.with_timeout(CALL_TIMEOUT);
        let dialed = match limited.wait(Conn::dial(&self.entry.socket_path)).await {
            Ok(dialed) => dialed.map_err(Error::from),
            Err(ended) => Err(Error::Ended(ended)),
        };
        let mut conn = RpcConn {
            conn: dialed?,
            calls: 0,
        };
        let hello = HelloParams {
            rpc_major: RPC_MAJOR,
            rpc_minor: RPC_MINOR,
            daemon_instance_id: self.cfg.daemon_instance_id.clone(),
            control_token: self.entry.control_token.clone(),
            ..HelloParams::default()
        };
        let IgnoredAny = conn.call(ctx, METHOD_HELLO, &hello).await?;
        Ok(conn)
    }

    /// Ends the watches. The host goes on.
    pub(super) fn close(&self) {
        if let Some(stream) = &self.watching.lock().stream {
            stream.close.cancel();
        }
    }

    /// Tells of changes to the agent's journal, from now on.
    pub async fn watch(self: &Arc<Self>, ctx: &CancelCtx, agent: &str) -> Result<Watch, Error> {
        let _opening = self.opening.lock().await;
        if let Some(watch) = self.watching.lock().watch(self, agent) {
            return Ok(watch);
        }
        let opened = async {
            let mut conn = self.dial(ctx).await?;
            let IgnoredAny = conn.call(ctx, "watch", &json!({})).await?;
            Ok(conn)
        };
        let conn = self.or_gone(ctx, opened.await).await?;
        let (watch, stream) = {
            let mut watching = self.watching.lock();
            let stream = watching.open();
            (watching.watch(self, agent), stream)
        };
        let reading = read_events(
            conn.conn,
            stream,
            self.watching.clone(),
            self.life.done().clone(),
        );
        if !self.life.go("harness-host-events", reading) {
            return Err("the daemon is stopping".to_string().into());
        }
        watch.ok_or(Error::Gone)
    }
}

impl Watching {
    fn open(&mut self) -> Stream {
        self.opened += 1;
        let stream = Stream {
            number: self.opened,
            close: CancellationToken::new(),
            lost: CancellationToken::new(),
        };
        self.stream = Some(stream.clone());
        stream
    }

    fn watch(&mut self, host: &Arc<Host>, agent: &str) -> Option<Watch> {
        let stream = self.stream.as_ref()?;
        let wake = Arc::new(Notify::new());
        let watchers = self.watchers.entry(agent.into()).or_default();
        watchers.push(wake.clone());
        Some(Watch {
            host: host.clone(),
            agent: agent.into(),
            wake,
            lost: stream.lost.clone(),
        })
    }
}

async fn read_events(
    mut conn: Conn,
    stream: Stream,
    watching: Arc<Mutex<Watching>>,
    stopped: CancellationToken,
) {
    loop {
        let event: Event = tokio::select! {
            biased;
            () = stream.close.cancelled() => break,
            () = stopped.cancelled() => break,
            event = conn.from.next() => match event {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        if event.r#type != "evt" {
            continue;
        }
        for wake in watching
            .lock()
            .watchers
            .get(&event.agent)
            .into_iter()
            .flatten()
        {
            wake.notify_one();
        }
    }
    drop(conn);
    let mut watching = watching.lock();
    let current = watching.stream.as_ref().map(|current| current.number);
    if current == Some(stream.number) {
        watching.stream = None;
        watching.watchers.clear();
    }
    drop(watching);
    stream.lost.cancel();
}

/// Dropping it ends the watch.
pub struct Watch {
    host: Arc<Host>,
    agent: String,
    wake: Arc<Notify>,
    lost: CancellationToken,
}

impl Watch {
    /// Returns once the journal changed after the last time that this returned. For one waiter.
    pub async fn woken(&self) {
        self.wake.notified().await;
    }

    /// Returns once the connection to the host is gone. Nothing wakes the watch from then on.
    pub async fn lost(&self) {
        self.lost.cancelled().await;
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut watching = self.host.watching.lock();
        if let Some(watchers) = watching.watchers.get_mut(&self.agent) {
            watchers.retain(|wake| !Arc::ptr_eq(wake, &self.wake));
            if watchers.is_empty() {
                watching.watchers.remove(&self.agent);
            }
        }
        if watching.watchers.is_empty()
            && let Some(idle) = watching.stream.take()
        {
            idle.close.cancel();
        }
    }
}

struct RpcConn {
    conn: Conn,
    calls: u32,
}

impl RpcConn {
    /// Waits until the deadline of the context, or for CALL_TIMEOUT when it has none. A cancellation does not cut it short.
    #[expect(
        clippy::disallowed_methods,
        reason = "it limits an answer over a socket"
    )]
    async fn call<T: DeserializeOwned>(
        &mut self,
        ctx: &CancelCtx,
        method: &str,
        params: &impl Serialize,
    ) -> Result<T, Error> {
        let deadline = ctx.deadline();
        let deadline = deadline.unwrap_or_else(|| Instant::now() + CALL_TIMEOUT);
        if deadline <= Instant::now() {
            return Err("i/o timeout".to_string().into());
        }
        self.calls += 1;
        let id = format!("{method}-{}", self.calls);
        let answer = match timeout_at(deadline, self.conn.ask(&id, method, params)).await {
            Ok(answer) => answer?,
            Err(_) => return Err("i/o timeout".to_string().into()),
        };
        if !answer.ok {
            return Err(Error::Refused(answer.error.unwrap_or_else(|| RpcError {
                code: "unknown".into(),
                message: format!("{method} refused"),
            })));
        }
        let result = answer.result.as_deref().map_or("null", RawValue::get);
        serde_json::from_str(result).map_err(|err| Error::Failed(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;
    use tokio::net::UnixListener;

    use super::*;

    #[tokio::test]
    async fn nothing_is_sent_after_the_deadline() {
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let path = dir.path().join("sock");
        let listener = UnixListener::bind(&path).unwrap();
        let conn = Conn::dial(&path.to_string_lossy()).await.unwrap();
        let (mut host, _) = listener.accept().await.unwrap();
        let mut conn = RpcConn { conn, calls: 0 };
        let (ctx, _limit) = CancelCtx::background().with_timeout(Duration::ZERO);

        let late = conn.call::<IgnoredAny>(&ctx, "stop", &json!({})).await;
        assert!(late.is_err());
        drop(conn);

        let mut sent = String::new();
        host.read_to_string(&mut sent).await.unwrap();
        assert_eq!(sent, "");
    }
}
