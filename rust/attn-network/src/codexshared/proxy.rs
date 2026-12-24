use std::collections::{BTreeMap, HashMap};

use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::json;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Mutex as Turn;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as Sent;

use super::{Message, Socket};
use crate::json::{self, Raw};

pub const REPLY_DELIVERING: &str = "codex-reply-delivering";

/// Runs once the reply was written, also when that failed.
pub type Delivered = Box<dyn FnOnce() + Send>;

/// Gets the reply to a request, and may change it.
pub type OnReply = Box<dyn FnOnce(Message) -> BoxFuture<(Message, Option<Delivered>)> + Send>;

/// A request that may go on to Codex, changed or not, or why it may not.
pub type Prepared = Result<(Message, Option<OnReply>), String>;

type Fields = BTreeMap<String, Raw>;

/// Carries messages between Codex's screen and its server until one of them goes. Await it to its end: it closes both.
pub async fn proxy<S: AsyncRead + AsyncWrite + Unpin>(
    ctx: &CancelCtx,
    down: WebSocketStream<S>,
    up: Socket,
    prepare: impl Fn(&CancelCtx, Message) -> BoxFuture<Prepared>,
    forward: impl Fn(&Message) -> bool,
) {
    let (ctx, _guard) = ctx.with_cancel();
    let (to_screen, mut from_screen) = down.split();
    let (mut to_server, mut from_server) = up.split();
    let to_screen = Turn::new(to_screen);
    let pending: Mutex<HashMap<String, OnReply>> = Mutex::default();
    let replies = async {
        while let Ok(Some(Ok(sent))) = ctx.wait(from_server.next()).await {
            let Some(mut data) = carried(&sent) else {
                continue;
            };
            let mut delivered = None;
            if let Ok(mut message) = json::read_object::<Message>(&data) {
                if message.is_reply() {
                    let on_reply = pending.lock().remove(message.id.text());
                    if let Some(on_reply) = on_reply {
                        (message, delivered) = on_reply(message).await;
                        data = rewrite_reply(data, &message);
                    }
                }
                if !forward(&message) {
                    continue;
                }
            }
            if delivered.is_some() {
                pausepoint::at(REPLY_DELIVERING).await;
            }
            let written = write(&ctx, &to_screen, like(&sent, data)).await;
            if let Some(delivered) = delivered {
                delivered();
            }
            if !written {
                break;
            }
        }
        ctx.cancel();
    };
    let requests = async {
        while let Ok(Some(Ok(sent))) = ctx.wait(from_screen.next()).await {
            let Some(mut data) = carried(&sent) else {
                continue;
            };
            let read = json::read_object::<Message>(&data).ok();
            if let Some(message) = read.filter(|message| !message.method.is_empty()) {
                let id = message.id.clone();
                let (message, on_reply) = match prepare(&ctx, message).await {
                    Ok(prepared) => prepared,
                    Err(why) => {
                        if write(&ctx, &to_screen, refusal(id, &why)).await {
                            continue;
                        }
                        break;
                    }
                };
                if let Some(on_reply) = on_reply
                    && !message.id.is_missing()
                {
                    pending.lock().insert(message.id.text().into(), on_reply);
                }
                match rewrite_params(&data, message) {
                    Ok(rewritten) => data = rewritten,
                    Err(_) => break,
                }
            }
            if !matches!(
                ctx.wait(to_server.send(like(&sent, data))).await,
                Ok(Ok(()))
            ) {
                break;
            }
        }
        ctx.cancel();
    };
    tokio::join!(replies, requests);
}

/// What a message holds, or nothing for one that only concerns the connection.
fn carried(sent: &Sent) -> Option<Vec<u8>> {
    matches!(sent, Sent::Text(_) | Sent::Binary(_)).then(|| sent.clone().into_data().to_vec())
}

fn like(sent: &Sent, data: Vec<u8>) -> Sent {
    match String::from_utf8(data) {
        Ok(text) if sent.is_text() => Sent::text(text),
        Ok(text) => Sent::binary(text.into_bytes()),
        Err(bytes) => Sent::binary(bytes.into_bytes()),
    }
}

async fn write<S: AsyncRead + AsyncWrite + Unpin>(
    ctx: &CancelCtx,
    to: &Turn<SplitSink<WebSocketStream<S>, Sent>>,
    message: Sent,
) -> bool {
    let sending = async { to.lock().await.send(message).await };
    matches!(ctx.wait(sending).await, Ok(Ok(())))
}

fn refusal(id: Raw, why: &str) -> Sent {
    let refusal = Message {
        id,
        error: Raw::of(&json!({"code": -32603, "message": why})),
        ..Message::default()
    };
    Sent::text(json::write(&refusal).unwrap_or_default())
}

fn rewrite_params(data: &[u8], message: Message) -> Result<Vec<u8>, String> {
    let mut fields: Fields = json::read_object(data)?;
    if !message.params.is_missing() {
        fields.insert("params".into(), message.params);
    }
    json::write(&fields).map(String::into_bytes)
}

fn rewrite_reply(data: Vec<u8>, message: &Message) -> Vec<u8> {
    let Ok(mut fields) = json::read_object::<Fields>(&data) else {
        return data;
    };
    for (name, value) in [("result", &message.result), ("error", &message.error)] {
        fields.remove(name);
        if !value.is_missing() {
            fields.insert(name.into(), value.clone());
        }
    }
    json::write(&fields).map_or(data, String::into_bytes)
}
