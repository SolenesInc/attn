use std::collections::{BTreeMap, HashMap};
use std::fmt::{Display, Formatter};

use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, CtxError, pausepoint};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::json::{self, Raw, record};

/// Past the largest answer a language server sends: the 2,362 uses of protocol.Ptr, attn's most used name, come to 547 KB.
const MAX_MESSAGE_BYTES: usize = 64 << 20;

const VERSION: &str = "2.0";
const OUTBOX_WRITING: &str = "codenav-outbox-writing";

record! {
    Message {
        jsonrpc: String = "jsonrpc",
        id: Raw = "id" skip_serializing_if,
        method: String = "method" skip_serializing_if,
        params: Raw = "params" skip_serializing_if,
        result: Raw = "result" skip_serializing_if,
        error: Option<RpcError> = "error" skip_serializing_if,
    }

    RpcError {
        code: i64 = "code",
        message: String = "message",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum CallError {
    Refused(RpcError),
    Ended(CtxError),
    Failed(String),
}

impl Display for CallError {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Refused(RpcError { code, message }) => write!(to, "{message} (code {code})"),
            CallError::Ended(ended) => ended.fmt(to),
            CallError::Failed(why) => to.write_str(why),
        }
    }
}

struct Outgoing {
    message: String,
    written: oneshot::Sender<Result<(), String>>,
    skippable: bool,
}

/// One conversation with a language server. The server's task writes each message whole, so a caller that stops waiting
/// never leaves half of one in the pipe.
pub(super) struct Conn {
    out: mpsc::Sender<Outgoing>,
    /// What is sent without a wait for the pipe, so that reading goes on while the server takes nothing in.
    unawaited: mpsc::UnboundedSender<String>,
    calls: Mutex<Calls>,
}

#[derive(Default)]
struct Calls {
    last_id: i64,
    pending: HashMap<String, oneshot::Sender<Message>>,
    closed: Option<String>,
}

pub(super) struct Outbox {
    awaited: mpsc::Receiver<Outgoing>,
    unawaited: mpsc::UnboundedReceiver<String>,
}

pub(super) trait Handle {
    fn answer(&self, method: &str, params: &Raw) -> Raw;
    fn heard(&self, method: &str, params: &Raw);
}

/// Forgets a call that nobody waits for any more.
struct Forget<'a> {
    conn: &'a Conn,
    id: String,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.conn.calls.lock().pending.remove(&self.id);
    }
}

impl Conn {
    pub fn new() -> (Conn, Outbox) {
        let (out, awaited) = mpsc::channel(1);
        let (sender, unawaited) = mpsc::unbounded_channel();
        let conn = Conn {
            out,
            unawaited: sender,
            calls: Mutex::default(),
        };
        (conn, Outbox { awaited, unawaited })
    }

    /// Reads until the stream ends, and answers why it did.
    pub async fn serve(&self, mut from: impl AsyncBufRead + Unpin, handle: &impl Handle) -> String {
        loop {
            let message = match read_message(&mut from).await {
                Ok(message) => message,
                Err(why) => {
                    self.close(&why);
                    return why;
                }
            };
            if message.method.is_empty() {
                let waiting = self.calls.lock().pending.remove(message.id.text());
                if let Some(waiting) = waiting {
                    let _ = waiting.send(message);
                }
            } else if message.id.is_missing() {
                handle.heard(&message.method, &message.params);
            } else {
                let answer = Message {
                    jsonrpc: VERSION.into(),
                    result: handle.answer(&message.method, &message.params),
                    id: message.id,
                    ..Message::default()
                };
                self.send_unawaited(&answer);
            }
        }
    }

    /// Fails the calls that wait, and those to come.
    pub fn close(&self, why: &str) {
        let mut calls = self.calls.lock();
        calls.closed.get_or_insert_with(|| why.into());
        calls.pending.clear();
    }

    fn ended(&self) -> String {
        let why = self.calls.lock().closed.clone().unwrap_or_default();
        format!("the language server's stream ended: {why}")
    }

    /// Sends what `make` gives once the pipe takes a message. Nothing waits between the two, so what `make` records as sent
    /// is sent unless `skippable` lets a dropped caller cancel it before it reaches the pipe.
    async fn send(&self, skippable: bool, make: impl FnOnce() -> Message) -> Result<(), String> {
        let gone = || "write to the language server: file already closed".to_string();
        let place = self.out.reserve().await.map_err(|_| gone())?;
        let message = json::write(&make())?;
        let (written, waiting) = oneshot::channel();
        place.send(Outgoing {
            message,
            written,
            skippable,
        });
        waiting.await.map_err(|_| gone())?
    }

    fn send_cancel(&self, id: i64) {
        self.send_unawaited(&Message {
            jsonrpc: VERSION.into(),
            method: "$/cancelRequest".into(),
            params: Raw::of(&serde_json::json!({ "id": id })),
            ..Message::default()
        });
    }

    fn send_unawaited(&self, message: &Message) {
        if let Ok(message) = json::write(message) {
            let _ = self.unawaited.send(message);
        }
    }

    pub async fn notify(&self, method: &str, params: &impl Serialize) -> Result<(), String> {
        self.notify_made(method, || Raw::of(params)).await
    }

    pub async fn notify_made(
        &self,
        method: &str,
        params: impl FnOnce() -> Raw,
    ) -> Result<(), String> {
        self.send(false, || Message {
            jsonrpc: VERSION.into(),
            method: method.into(),
            params: params(),
            ..Message::default()
        })
        .await
    }

    pub async fn call(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &impl Serialize,
    ) -> Result<Raw, CallError> {
        let (answer, reply) = oneshot::channel();
        let id = {
            let mut calls = self.calls.lock();
            if calls.closed.is_some() {
                drop(calls);
                return Err(CallError::Failed(self.ended()));
            }
            calls.last_id += 1;
            let id = calls.last_id;
            calls.pending.insert(id.to_string(), answer);
            id
        };
        let _forget = Forget {
            conn: self,
            id: id.to_string(),
        };
        let asked = Message {
            jsonrpc: VERSION.into(),
            id: Raw::of(&id),
            method: method.into(),
            params: Raw::of(params),
            ..Message::default()
        };
        match ctx.wait(self.send(true, || asked)).await {
            Ok(sent) => sent.map_err(CallError::Failed)?,
            Err(ended) => {
                self.send_cancel(id);
                return Err(CallError::Ended(ended));
            }
        }
        match ctx.wait(reply).await {
            Ok(Ok(Message {
                error: Some(error), ..
            })) => Err(CallError::Refused(error)),
            Ok(Ok(reply)) => Ok(reply.result),
            Ok(Err(_)) => Err(CallError::Failed(self.ended())),
            Err(ended) => {
                self.send_cancel(id);
                Err(CallError::Ended(ended))
            }
        }
    }
}

impl Outbox {
    /// Writes until the pipe refuses a message. The server's exit drops it.
    pub async fn write_to(&mut self, mut to: impl AsyncWrite + Unpin) {
        loop {
            let (message, written, skippable) = tokio::select! {
                Some(message) = self.unawaited.recv() => (message, None, false),
                Some(Outgoing {
                    message,
                    written,
                    skippable,
                }) = self.awaited.recv() => (message, Some(written), skippable),
                else => return,
            };
            if written.is_some() {
                pausepoint::at(OUTBOX_WRITING).await;
            }
            if skippable && written.as_ref().is_some_and(oneshot::Sender::is_closed) {
                continue;
            }
            let framed = format!("Content-Length: {}\r\n\r\n{message}", message.len());
            let sent = async {
                to.write_all(framed.as_bytes()).await?;
                to.flush().await
            };
            let sent = sent.await.map_err(|err| os_error(&err));
            if let Some(written) = written {
                let _ = written.send(sent);
            }
        }
    }
}

/// A field's name as Go writes it: a capital after each dash.
fn header_name(name: &str) -> String {
    if name.contains(' ') {
        return name.into();
    }
    let parts = name.split('-').map(|part| {
        let (first, rest) = part.split_at(part.chars().next().map_or(0, char::len_utf8));
        first.to_ascii_uppercase() + &rest.to_ascii_lowercase()
    });
    parts.collect::<Vec<_>>().join("-")
}

async fn read_message(from: &mut (impl AsyncBufRead + Unpin)) -> Result<Message, String> {
    let mut header: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = from.read_until(b'\n', &mut line).await;
        read.map_err(|err| os_error(&err))?;
        if line.last() != Some(&b'\n') {
            return Err("EOF".into());
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end();
        if text.is_empty() {
            break;
        }
        let Some((name, value)) = text.split_once(':') else {
            let text = attn_rt::golang::quote(text);
            return Err(format!("malformed MIME header line: {text}"));
        };
        let values = header.entry(header_name(name)).or_default();
        values.push(value.trim().to_string());
    }
    let length = header
        .get("Content-Length")
        .and_then(|values| values[0].parse::<usize>().ok());
    let length = length.ok_or_else(|| {
        let fields = header
            .iter()
            .map(|(name, values)| format!("{name}:[{}]", values.join(" ")));
        let fields = fields.collect::<Vec<_>>().join(" ");
        format!("a message with no Content-Length: map[{fields}]")
    })?;
    if length > MAX_MESSAGE_BYTES {
        return Err(format!(
            "a message of {length} bytes; attn reads language server messages up to {MAX_MESSAGE_BYTES} bytes"
        ));
    }
    let mut body = vec![0; length];
    let read = from.read_exact(&mut body).await;
    read.map_err(|err| match err.kind() {
        std::io::ErrorKind::UnexpectedEof => "unexpected EOF".into(),
        _ => os_error(&err),
    })?;
    json::read_object(&body).map_err(|err| format!("a message that is not JSON: {err}"))
}
