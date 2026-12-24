//! Speaks with Codex's app server over its socket, for attn itself and between Codex's own screen and the server.

mod dir;
mod proxy;

use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use attn_rt::golang::filepath::eval_symlinks;
use attn_rt::golang::text::os_error;
use attn_rt::{BoxFuture, CancelCtx, CtxError, Lifetime, files};
use futures_util::future::OptionFuture;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;
use tokio::net::UnixStream;
use tokio::sync::{Mutex as Turn, oneshot};
use tokio_tungstenite::tungstenite::Message as Sent;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{WebSocketStream, client_async_with_config};
use tokio_util::sync::CancellationToken;

use crate::http::innermost;
use crate::json::{self, Raw, record};

pub use dir::{WORKING_CHECK_TIMER, socket_dir};
pub use proxy::{Delivered, OnReply, Prepared, REPLY_DELIVERING, proxy};

pub type Socket = WebSocketStream<UnixStream>;

record! {
    Message {
        id: Raw = "id" skip_serializing_if,
        method: String = "method" skip_serializing_if,
        params: Raw = "params" skip_serializing_if,
        result: Raw = "result" skip_serializing_if,
        error: Raw = "error" skip_serializing_if,
    }

    ClientInfo {
        name: String = "name",
        version: String = "version",
    }

    Initialized {
        user_agent: String = "userAgent",
    }
}

impl Message {
    fn is_reply(&self) -> bool {
        self.method.is_empty() && !self.id.is_missing()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    /// Codex answered with an error.
    Refused {
        method: String,
        reply: Raw,
    },
    /// The caller's time was over, or the caller gave up.
    Ended(CtxError),
    Failed(String),
}

impl Display for CallError {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Refused { method, reply } => write!(to, "codex {method}: {}", reply.text()),
            CallError::Ended(ended) => ended.fmt(to),
            CallError::Failed(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for CallError {}

impl From<CtxError> for CallError {
    fn from(ended: CtxError) -> CallError {
        CallError::Ended(ended)
    }
}

impl From<String> for CallError {
    fn from(why: String) -> CallError {
        CallError::Failed(why)
    }
}

/// Connects to the socket, also when Codex has removed the link to it.
pub async fn dial(ctx: &CancelCtx, path: &str) -> Result<Socket, CallError> {
    let link = path.to_string();
    let path = files::run(move |fs| match eval_symlinks(fs, &link) {
        Ok(resolved) => resolved,
        Err(_) => dir::socket_behind_removed_link(fs, &link).unwrap_or(link),
    })
    .await;
    let dialed = async {
        let connected = attn_rt::process::dial(&path).await;
        let stream =
            connected.map_err(|err| format!("dial unix {path}: connect: {}", os_error(&err)))?;
        let unlimited = WebSocketConfig::default()
            .max_message_size(None)
            .max_frame_size(None);
        let opened = client_async_with_config("ws://localhost/rpc", stream, Some(unlimited)).await;
        let (socket, _) = opened.map_err(|err| innermost(&err))?;
        Ok(socket)
    };
    ctx.wait(dialed).await?
}

/// Called for each message that is no reply, in the order they arrive. The next one waits until it is done.
pub type Observe = Box<dyn FnMut(Message) -> BoxFuture<()> + Send>;

pub struct Client {
    /// Gone once the connection is closed.
    out: Turn<Option<SplitSink<Socket, Sent>>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Message>>>,
    next: AtomicU64,
    closing: CancellationToken,
    done: CancellationToken,
    lost: OnceLock<String>,
    server_version: OnceLock<String>,
}

/// A call that waits for its reply. Dropping it forgets the call.
struct Waiting<'a> {
    client: &'a Client,
    id: String,
    reply: oneshot::Receiver<Message>,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.client.pending.lock().remove(&self.id);
    }
}

impl Waiting<'_> {
    fn arrived(&mut self) -> Option<Message> {
        self.reply.try_recv().ok()
    }
}

impl Client {
    /// Connects and introduces attn. The lifetime's task reads the connection until it closes.
    pub async fn connect(
        ctx: &CancelCtx,
        life: &Lifetime,
        path: &str,
        info: &ClientInfo,
        observe: Option<Observe>,
    ) -> Result<Arc<Client>, CallError> {
        let (out, incoming) = dial(ctx, path).await?.split();
        let client = Arc::new(Client {
            out: Turn::new(Some(out)),
            pending: Mutex::default(),
            next: AtomicU64::new(0),
            closing: CancellationToken::new(),
            done: CancellationToken::new(),
            lost: OnceLock::new(),
            server_version: OnceLock::new(),
        });
        let reader = client.clone();
        let stopped = life.done().clone();
        let reading = async move {
            let ended = async {
                tokio::select! {
                    () = stopped.cancelled() => {}
                    () = reader.closing.cancelled() => {}
                }
            };
            let observing = reader.read(incoming, observe, ended).await;
            reader.closing.cancel();
            let disconnecting = async { drop(reader.out.lock().await.take()) };
            tokio::join!(disconnecting, OptionFuture::from(observing));
            reader.done.cancel();
        };
        if !life.go("codex-client", reading) {
            return Err(CallError::Failed("the daemon is stopping".into()));
        }
        match client.introduce(ctx, info).await {
            Err(err) => {
                client.close();
                Err(err)
            }
            Ok(()) => Ok(client),
        }
    }

    async fn introduce(&self, ctx: &CancelCtx, info: &ClientInfo) -> Result<(), CallError> {
        let params = json!({
            "clientInfo": info,
            "capabilities": {"experimentalApi": true},
        });
        let reply = self.call(ctx, "initialize", &params).await?;
        let reply: Initialized = reply.read_object().unwrap_or_default();
        let _ = self
            .server_version
            .set(user_agent_version(&reply.user_agent).into());
        let initialized = Message {
            method: "initialized".into(),
            ..Message::default()
        };
        self.write(ctx, &initialized).await
    }

    pub fn server_version(&self) -> &str {
        self.server_version.get().map_or("", String::as_str)
    }

    /// Reads until the connection is lost or `ended`. Answers the observing that was not done by then.
    async fn read(
        &self,
        mut incoming: SplitStream<Socket>,
        mut observe: Option<Observe>,
        ended: impl Future<Output = ()>,
    ) -> Option<BoxFuture<()>> {
        let mut ended = std::pin::pin!(ended);
        loop {
            let arrived = tokio::select! {
                biased;
                () = &mut ended => return None,
                arrived = incoming.next() => arrived,
            };
            let data = match arrived {
                Some(Ok(Sent::Close(_))) | None => {
                    self.lose("codex disconnected".into());
                    return None;
                }
                Some(Err(err)) => {
                    self.lose(innermost(&err));
                    return None;
                }
                Some(Ok(sent)) => sent.into_data(),
            };
            let Ok(message) = json::read_object::<Message>(&data) else {
                continue;
            };
            if message.is_reply() {
                let waiting = self.pending.lock().remove(message.id.text());
                if let Some(waiting) = waiting {
                    let _ = waiting.send(message);
                }
            } else if let Some(observe) = &mut observe {
                let mut observing = observe(message);
                tokio::select! {
                    () = &mut observing => {}
                    () = &mut ended => return Some(observing),
                }
            }
        }
    }

    fn lose(&self, why: String) {
        let _ = self.lost.set(why);
    }

    pub async fn call(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &impl Serialize,
    ) -> Result<Raw, CallError> {
        let id = (self.next.fetch_add(1, Ordering::Relaxed) + 1).to_string();
        let asked = Message {
            id: Raw::of(&id.parse::<u64>().unwrap_or_default()),
            method: method.into(),
            params: Raw::of(params),
            ..Message::default()
        };
        let (answer, reply) = oneshot::channel();
        self.pending.lock().insert(id.clone(), answer);
        let mut waiting = Waiting {
            client: self,
            id,
            reply,
        };
        let sent = self.write(ctx, &asked).await;
        let reply = match sent {
            Err(why) => waiting.arrived().ok_or(why)?,
            Ok(()) => tokio::select! {
                biased;
                Ok(reply) = &mut waiting.reply => reply,
                ended = ctx.done() => return Err(ended.into()),
                () = self.done.cancelled() => {
                    waiting.arrived().ok_or_else(|| self.why_lost())?
                }
            },
        };
        if reply.error.is_missing() {
            return Ok(reply.result);
        }
        Err(CallError::Refused {
            method: method.into(),
            reply: reply.error,
        })
    }

    fn why_lost(&self) -> String {
        let lost = self.lost.get().cloned();
        lost.unwrap_or_else(|| "codex disconnected".into())
    }

    pub async fn respond(
        &self,
        ctx: &CancelCtx,
        id: &Raw,
        result: &impl Serialize,
    ) -> Result<(), CallError> {
        let reply = Message {
            id: id.clone(),
            result: Raw::of(result),
            ..Message::default()
        };
        self.write(ctx, &reply).await
    }

    /// A message that is cut off by the context closes the connection, because Codex has stopped reading it.
    async fn write(&self, ctx: &CancelCtx, message: &Message) -> Result<(), CallError> {
        let text = json::write(message)?;
        let sending = async {
            let mut out = ctx.wait(self.out.lock()).await?;
            let out = out.as_mut().ok_or_else(|| self.why_lost())?;
            match ctx.wait(out.send(Sent::text(text))).await {
                Err(ended) => {
                    self.close();
                    Err(ended.into())
                }
                Ok(sent) => Ok(sent.map_err(|err| innermost(&err))?),
            }
        };
        tokio::select! {
            biased;
            () = self.closing.cancelled() => Err(self.why_lost().into()),
            sent = sending => sent,
        }
    }

    pub fn close(&self) {
        self.closing.cancel();
    }

    /// Cancelled once the connection is closed, from either end, and the last message is observed.
    pub fn done(&self) -> &CancellationToken {
        &self.done
    }

    pub fn connected(&self) -> bool {
        !self.done.is_cancelled()
    }
}

/// The version in "codex/1.2.3 (…)".
pub fn user_agent_version(user_agent: &str) -> &str {
    let after = user_agent.split_once('/').map_or("", |(_, after)| after);
    after.split(' ').next().unwrap_or_default()
}
