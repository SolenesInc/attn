use std::collections::HashMap;
use std::fmt;
use std::io;
use std::time::SystemTime;

use attn_git::Cause;
use attn_harness::RawJson;
use attn_rt::golang::rfc3339_nano_local;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, CtxError, gojson, golang};
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INTERNAL_ERROR: i64 = -32603;

gojson::from_json! {
    #[derive(Clone, Serialize)]
    pub struct Message {
        #[serde(skip_serializing_if = "String::is_empty")]
        pub jsonrpc: String,
        #[serde(skip_serializing_if = "RawJson::is_empty")]
        pub id: RawJson as "RawJson::deserialize",
        #[serde(skip_serializing_if = "String::is_empty")]
        pub method: String,
        #[serde(skip_serializing_if = "RawJson::is_empty")]
        pub params: RawJson as "RawJson::deserialize",
        #[serde(skip_serializing_if = "RawJson::is_empty")]
        pub result: RawJson as "RawJson::deserialize",
        #[serde(skip_serializing_if = "Option::is_none")]
        pub error: Option<Failure>,
    }

    #[derive(Clone, Serialize)]
    pub struct Failure {
        pub code: i64,
        pub message: String,
    }
}
gojson::to_json!(Message, Failure);

impl Message {
    pub fn id_key(&self) -> &str {
        self.id.text().trim_matches([' ', '\t', '\r', '\n'])
    }

    pub fn failure(id: &RawJson, code: i64, message: impl Into<String>) -> Message {
        Message {
            jsonrpc: "2.0".into(),
            id: id.clone(),
            error: Some(Failure {
                code,
                message: message.into(),
            }),
            ..Message::default()
        }
    }

    pub fn result(id: &RawJson, result: &impl Serialize) -> Message {
        match golang::json(result) {
            Ok(result) => Message {
                jsonrpc: "2.0".into(),
                id: id.clone(),
                result: RawJson::new(result),
                ..Message::default()
            },
            Err(_) => Message::failure(id, INTERNAL_ERROR, "marshal JSON-RPC result"),
        }
    }
}

/// Why a program gave no answer, or a refusing one, in Go's words. `attn_harness::cause` finds the end of the context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallError {
    message: String,
    ended: Option<CtxError>,
}

impl CallError {
    pub fn ended(message: impl Into<String>, ended: CtxError) -> CallError {
        CallError {
            message: message.into(),
            ended: Some(ended),
        }
    }

    /// Go's %w: other words for the same cause.
    pub fn reworded(self, words: impl FnOnce(&str) -> String) -> CallError {
        CallError {
            message: words(&self.message),
            ended: self.ended,
        }
    }
}

impl From<String> for CallError {
    fn from(message: String) -> CallError {
        CallError {
            message,
            ended: None,
        }
    }
}

impl From<CtxError> for CallError {
    fn from(ended: CtxError) -> CallError {
        CallError::ended(ended.to_string(), ended)
    }
}

impl From<CallError> for attn_git::Error {
    fn from(err: CallError) -> attn_git::Error {
        let cause = err.ended.map_or(Cause::Other, Cause::Ended);
        attn_git::Error::caused(err.message, cause)
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

impl std::error::Error for CallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.ended.as_ref().map(|ended| ended as _)
    }
}

#[derive(Debug)]
pub enum SendError {
    Ended(CtxError),
    Failed(String),
}

type Writer = Box<dyn AsyncWrite + Send + Unpin>;

#[derive(Default)]
struct Pending {
    waiting: HashMap<String, oneshot::Sender<Message>>,
    asked: u64,
    closed: bool,
}

/// One program that speaks JSON-RPC, a message a line. Both sides ask and answer.
pub struct Peer {
    label: String,
    /// Empty once the connection is closed.
    writer: tokio::sync::Mutex<Option<Writer>>,
    hung_up: CancellationToken,
    pending: Mutex<Pending>,
}

struct Asked<'a> {
    peer: &'a Peer,
    id: String,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.peer.pending.lock().waiting.remove(&self.id);
    }
}

impl Peer {
    pub fn new(label: String, writer: impl AsyncWrite + Send + Unpin + 'static) -> Peer {
        Peer {
            label,
            writer: tokio::sync::Mutex::new(Some(Box::new(writer))),
            hung_up: CancellationToken::new(),
            pending: Mutex::default(),
        }
    }

    /// Fires when a write did not get through whole, after which nothing more can be said.
    pub fn hung_up(&self) -> &CancellationToken {
        &self.hung_up
    }

    pub async fn close(&self) {
        self.hung_up.cancel();
        self.writer.lock().await.take();
    }

    /// A message that is cut off, also by a caller that leaves, closes the connection.
    pub async fn send(&self, ctx: &CancelCtx, message: &Message) -> Result<(), SendError> {
        let mut line = golang::json(message).map_err(|err| SendError::Failed(err.to_string()))?;
        line.push('\n');
        let mut slot = ctx
            .wait(self.writer.lock())
            .await
            .map_err(SendError::Ended)?;
        let gone = || SendError::Failed("use of closed network connection".into());
        let mut writer = slot.take().ok_or_else(gone)?;
        let cut_off = self.hung_up.clone().drop_guard();
        let written = tokio::select! {
            biased;
            () = self.hung_up.cancelled() => return Err(gone()),
            written = writer.write_all(line.as_bytes()) => written,
            ended = ctx.done() => return Err(SendError::Ended(ended)),
        };
        written.map_err(|err: io::Error| SendError::Failed(os_error(&err)))?;
        cut_off.disarm();
        *slot = Some(writer);
        Ok(())
    }

    /// Fails every request that waits for its answer, and every later one.
    pub fn close_pending(&self, why: &str) {
        let waiting = {
            let mut pending = self.pending.lock();
            pending.closed = true;
            std::mem::take(&mut pending.waiting)
        };
        for answer in waiting.into_values() {
            let _ = answer.send(Message::failure(&RawJson::default(), INTERNAL_ERROR, why));
        }
    }

    /// False when nobody waits for the answer: its id is unknown, or its request has ended or was answered before.
    pub fn route_response(&self, message: Message) -> bool {
        let waiting = self.pending.lock().waiting.remove(message.id_key());
        waiting.is_some_and(|answer| answer.send(message).is_ok())
    }

    /// Gives the JSON of the result, empty when the answer has none.
    pub async fn request(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &(impl Serialize + Sync),
    ) -> Result<RawJson, CallError> {
        let label = &self.label;
        let params =
            golang::json(params).map_err(|err| format!("marshal {label} request params: {err}"))?;
        let (answer, mut answered) = oneshot::channel();
        let asked = {
            let mut pending = self.pending.lock();
            if pending.closed {
                return Err(format!("{label} connection is closed").into());
            }
            pending.asked += 1;
            let id = pending.asked.to_string();
            pending.waiting.insert(id.clone(), answer);
            Asked { peer: self, id }
        };
        let request = Message {
            jsonrpc: "2.0".into(),
            id: RawJson::new(asked.id.clone()),
            method: method.into(),
            params: RawJson::new(params),
            ..Message::default()
        };
        if let Err(err) = self.send(ctx, &request).await {
            return Err(match err {
                SendError::Ended(ended) => self.unanswered(ctx, method, "write", &ended),
                SendError::Failed(err) => match ctx.err() {
                    Some(ended) => self.unanswered(ctx, method, "write", &ended),
                    None => format!("send {label} {method} request: {err}").into(),
                },
            });
        }
        let response = tokio::select! {
            biased;
            response = &mut answered => response.unwrap_or_default(),
            ended = ctx.done() => return Err(self.unanswered(ctx, method, "response", &ended)),
        };
        match response.error {
            Some(failure) => Err(format!("{label} {method}: {}", failure.message).into()),
            None => Ok(response.result),
        }
    }

    /// `request` for a method whose answer must have a result.
    pub async fn ask<T: DeserializeOwned>(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &(impl Serialize + Sync),
    ) -> Result<T, CallError> {
        let label = &self.label;
        let result = self.request(ctx, method, params).await?;
        if result.is_empty() {
            return Err(format!("{label} {method} returned no result").into());
        }
        gojson::parse(result.text().as_bytes())
            .map_err(|err| format!("decode {label} {method} result: {err}").into())
    }

    fn unanswered(
        &self,
        ctx: &CancelCtx,
        method: &str,
        phase: &str,
        ended: &CtxError,
    ) -> CallError {
        let label = &self.label;
        let message = match (ended, ctx.deadline()) {
            (CtxError::DeadlineExceeded, Some(deadline)) => format!(
                "{label} {method} {phase} deadline {} exceeded: context deadline exceeded",
                rfc3339_nano_local(wall_time(deadline))
            ),
            (CtxError::DeadlineExceeded, None) => {
                format!("{label} {method} {phase} canceled: context deadline exceeded")
            }
            _ => format!("{label} {method} {phase} canceled: context canceled"),
        };
        CallError::ended(message, ended.clone())
    }
}

fn wall_time(at: Instant) -> SystemTime {
    #[expect(
        clippy::disallowed_methods,
        reason = "it turns a deadline of a real timer into a time to show"
    )]
    let (now, wall) = (Instant::now(), SystemTime::now());
    match at.checked_duration_since(now) {
        Some(left) => wall + left,
        None => wall - now.duration_since(at),
    }
}
