use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_harness::chatlog::Failure;
use attn_protocol::ChatFailure;
use attn_rt::{BoxFuture, CancelCtx, gojson, golang, pausepoint};
use serde::Serialize;
use serde_json::value::RawValue;

use super::conn::{Conn, Serves, write_line};
use super::error::{CallErrorCode, CallRejected, Error, Unanswerable};
use super::lines::Lines;
use super::transport::{Channel, NewChannel, OpenError, RejectReason, Requests};

/// The largest request that a call carries in the message which opens its channel. Go's receipt: x/crypto v0.58.0 carried
/// at most 262118 bytes with a 4-byte kind, and this leaves room for the kind. A frame holds twice as much.
pub const MAX_CALL_REQUEST: usize = 255 << 10;

const CHANNEL_OPENING: &str = "bridge-channel-opening";

/// Takes a channel that the peer opens. The next channel waits until it returns, so what must keep the peer's order is
/// done in it, and the rest in a task that it starts.
pub type Handler = Arc<dyn Fn(Conn, NewChannel) -> BoxFuture<()> + Send + Sync>;

pub type Handlers = HashMap<String, Handler>;

/// What says where a request belongs: `cmd`, and the field that names its place. It goes ahead of a request too large for
/// the message that opens the channel.
pub type Route = BTreeMap<String, String>;

pub(super) async fn dispatch(conn: &Conn, mut serves: Serves) {
    let daemon = &conn.peer().daemon_id;
    if let Some(after) = &serves.after {
        tokio::select! {
            () = after.cancelled() => {}
            _ = conn.ctx().done() => {
                while let Some(incoming) = serves.incoming.recv().await {
                    let why = format!("the bridge to daemon {daemon} ended before its handlers were ready");
                    incoming.reject(RejectReason::ConnectionFailed, why);
                }
                return;
            }
        }
    }
    while let Some(incoming) = serves.incoming.recv().await {
        if let Some(handle) = serves.handlers.get(incoming.kind()) {
            handle(conn.clone(), incoming).await;
            continue;
        }
        let kind = golang::quote(incoming.kind());
        let why = format!("daemon {daemon} has no bridge handler for {kind}");
        incoming.reject(RejectReason::UnknownChannelType, why);
    }
}

#[derive(Serialize)]
struct BodyFollows<'a> {
    bridge_body: bool,
    route: &'a Route,
}

gojson::from_json! {
    struct Header {
        bridge_body: bool,
        route: Route,
    }

    struct Reply {
        error: String,
        error_code: Option<CallErrorCode>,
        failure: Option<ChatFailure>,
        |
        response,
    }
}

#[derive(Serialize)]
struct Answered {
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<CallErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<ChatFailure>,
}

fn words(err: impl std::fmt::Display) -> String {
    err.to_string()
}

impl Conn {
    /// Opens a channel to the peer's handler of that kind.
    pub async fn open(
        &self,
        ctx: &CancelCtx,
        kind: &str,
        header: &[u8],
    ) -> Result<(Channel, Requests), Error> {
        let opens = async {
            pausepoint::at(CHANNEL_OPENING).await;
            self.transport().open(kind, header).await
        };
        let daemon = &self.peer().daemon_id;
        tokio::select! {
            opened = opens => opened.map_err(|err| match err {
                OpenError::Ended(err) => err,
                OpenError::Rejected { reason, message } => Error::rejected(CallRejected {
                    kind: kind.into(),
                    reason: message,
                    code: Some(reason),
                    error_code: None,
                    failure: None,
                }),
            }),
            err = ctx.done() => Err(err.into()),
            _ = self.ctx().done() => Err(Error::of(
                super::error::Kind::Closed,
                format!("bridge to {daemon} ended while opening {kind}"),
            )),
        }
    }

    /// Asks the peer, and gives the JSON that it answers with.
    pub async fn call(
        &self,
        ctx: &CancelCtx,
        kind: &str,
        request: &impl Serialize,
        route: &Route,
    ) -> Result<gojson::Raw, Error> {
        let call = format!("bridge call {kind}");
        let mut payload = golang::json(request)
            .map_err(|err| Error::new(words(err)).within(&format!("{call}: encode request")))?
            .into_bytes();
        let large = payload.len() > MAX_CALL_REQUEST;
        let header = if large {
            let follows = BodyFollows {
                bridge_body: true,
                route,
            };
            golang::json(&follows)
                .map_err(|err| Error::new(words(err)))?
                .into_bytes()
        } else {
            std::mem::take(&mut payload)
        };
        let (channel, _) = self.open(ctx, kind, &header).await?;
        let exchange = async {
            if large {
                payload.push(b'\n');
                channel.write(&payload).await?;
            }
            let read = |err: Error| err.within(&format!("{call}: read response"));
            let line = Lines::new(Arc::new(channel)).next().await.map_err(read)?;
            gojson::parse::<Reply>(&line).map_err(|err| read(Error::new(words(err))))
        };
        let reply = ctx.wait(exchange).await??;
        if reply.error.is_empty() && reply.error_code.is_none() {
            return Ok(reply.response);
        }
        Err(Error::rejected(CallRejected {
            kind: kind.into(),
            reason: reply.error,
            code: None,
            error_code: reply.error_code,
            failure: reply.failure.map(Failure::of_wire),
        }))
    }
}

/// What a call says about itself before its handler decides on it: the whole request, or the route of a large one.
pub fn call_header(incoming: &NewChannel) -> Vec<u8> {
    match gojson::parse::<Header>(incoming.header()) {
        Ok(header) if header.bridge_body => {
            golang::json(&header.route).unwrap_or_default().into_bytes()
        }
        _ => incoming.header().to_vec(),
    }
}

/// Answers one call. The context of `handle` ends when the caller goes away, and `handle` still runs to its end.
pub async fn answer<T: Serialize, E: Into<Unanswerable>, F: Future<Output = Result<T, E>>>(
    parent: &CancelCtx,
    incoming: NewChannel,
    handle: impl FnOnce(CancelCtx, Vec<u8>) -> F,
) {
    if parent.err().is_some() {
        return incoming.reject(RejectReason::ConnectionFailed, "bridge session ended");
    }
    let mut request = incoming.header().to_vec();
    let (channel, _) = incoming.accept();
    let channel = Arc::new(channel);
    if gojson::parse::<Header>(&request).is_ok_and(|header| header.bridge_body) {
        match Lines::new(channel.clone()).next().await {
            Ok(body) => request = body,
            Err(_) => return,
        }
    }
    let (ctx, cancel) = parent.with_cancel();
    let hangs_up = async {
        let mut rest = [0; 512];
        while matches!(channel.read(&mut rest).await, Ok(read) if read > 0) {}
        cancel.cancel();
        std::future::pending::<()>().await;
    };
    let answers = async {
        let response = handle(ctx, request).await;
        if parent.err().is_some() {
            return;
        }
        let written = response.map_err(Into::into).and_then(|response| {
            let text = golang::json(&response).map_err(words)?;
            Ok(RawValue::from_string(text).map_err(words)?)
        });
        let answered = match written {
            Ok(response) => Answered {
                response: Some(response),
                error: String::new(),
                error_code: None,
                failure: None,
            },
            Err(Unanswerable {
                reason,
                error_code,
                failure,
            }) => Answered {
                response: None,
                error: reason,
                error_code,
                failure: failure.as_ref().map(Failure::wire),
            },
        };
        if write_line(&channel, &answered).await.is_ok() {
            channel.close_write();
        }
    };
    tokio::select! {
        () = answers => {}
        () = hangs_up => {}
    }
}
