use std::io::ErrorKind;
use std::time::Duration;

use attn_foundation::buildinfo;
use attn_ptyhost::conn::{Conn, ConnError, Incoming, parsed};
use attn_ptyhost::ptyworker::{
    self, EventEnvelope, HelloParams, HelloResult, KittyImageResult, ResponseEnvelope, RpcError,
};
use attn_rt::{CancelCtx, CtxError, clock, gojson};
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use tokio::time::{Instant, timeout_at};

use super::worker::{Session, WorkerBackend};
use super::{Error, Kind, OutputEvent, observed_at};
use crate::pty::{KittyImage, KittyImageFormat, Observation, SOURCE_UNKNOWN};

pub(super) const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(5);
const DIAL_TIMEOUT: Duration = Duration::from_secs(2);

/// The params of a method that takes none.
#[derive(Serialize)]
pub(super) struct Nothing {}

pub(super) type Answer = Option<Box<RawValue>>;

pub(super) enum Frame {
    Response(ResponseEnvelope),
    Event(Box<EventEnvelope>),
}

/// The next frame. A caller that stops waiting loses no part of it.
pub(super) async fn next_frame(from: &mut Incoming) -> Result<Frame, ConnError> {
    let line = from.line().await?;
    let event: EventEnvelope = parsed(line)?;
    match event.kind.as_str() {
        "evt" => Ok(Frame::Event(Box::new(event))),
        "res" => Ok(Frame::Response(parsed(line)?)),
        _ => Err(ConnError::Unreadable("unknown frame type".into())),
    }
}

pub(super) async fn answer_to(
    from: &mut Incoming,
    id: &str,
) -> Result<ResponseEnvelope, ConnError> {
    loop {
        if let Frame::Response(answer) = next_frame(from).await?
            && answer.id == id
        {
            return Ok(answer);
        }
    }
}

/// When a call ends that starts now: where its context ends, or after 5 s for one without a deadline.
#[expect(
    clippy::disallowed_methods,
    reason = "it limits an answer over a socket"
)]
pub(super) fn rpc_deadline(ctx: &CancelCtx) -> Instant {
    ctx.deadline()
        .unwrap_or_else(|| Instant::now() + DEFAULT_RPC_TIMEOUT)
}

fn unanswered(socket: &str) -> ConnError {
    let from = if cfg!(target_os = "linux") { "@" } else { "" };
    let why = format!("read unix {from}->{socket}: i/o timeout");
    ConnError::Receive(ErrorKind::TimedOut, why)
}

/// One exchange with a host. A cancelled context does not cut it: a request that was sent is waited for.
#[expect(
    clippy::disallowed_methods,
    reason = "it limits an answer over a socket"
)]
pub(super) async fn within<T>(
    until: Option<Instant>,
    socket: &str,
    exchange: impl Future<Output = Result<T, ConnError>>,
) -> Result<T, ConnError> {
    match until {
        None => exchange.await,
        Some(until) if until <= Instant::now() => Err(unanswered(socket)),
        Some(until) => match timeout_at(until, exchange).await {
            Ok(done) => done,
            Err(_) => Err(unanswered(socket)),
        },
    }
}

async fn dial(ctx: &CancelCtx, until: Instant, socket: &str) -> Result<Conn, Error> {
    #[expect(
        clippy::disallowed_methods,
        reason = "it limits an answer over a socket"
    )]
    let left = until.saturating_duration_since(Instant::now());
    let dialed = tokio::select! {
        biased;
        why = ctx.done() => Err(why),
        dialed = Conn::dial_within(left.min(DIAL_TIMEOUT), socket) => Ok(dialed),
    };
    match dialed {
        Ok(dialed) => Ok(dialed?),
        Err(CtxError::DeadlineExceeded) => {
            let why = format!("dial unix {socket}: i/o timeout");
            Err(ConnError::Dial(ErrorKind::TimedOut, why).into())
        }
        Err(why) => {
            let text = format!("dial unix {socket}: operation was canceled");
            Err(Error::from(why).reworded(text))
        }
    }
}

pub(super) fn rpc_error(session_id: &str, err: Option<RpcError>) -> Error {
    let Some(err) = err else {
        return Error::new("worker rpc error");
    };
    match err.code.as_str() {
        ptyworker::ERR_SESSION_NOT_FOUND => Error::says(Kind::SessionNotFound, session_id),
        ptyworker::ERR_IMAGE_NOT_FOUND => Error::says(Kind::ImageNotFound, &err.message),
        ptyworker::ERR_INPUT_QUEUE_FULL => Error::says(Kind::InputQueueFull, &err.message),
        _ => Error::new(err.message),
    }
}

pub(super) fn accepted(session_id: &str, answer: ResponseEnvelope) -> Result<Answer, Error> {
    match answer.ok {
        true => Ok(answer.result),
        false => Err(rpc_error(session_id, answer.error)),
    }
}

pub(super) fn decode<T: DeserializeOwned>(answer: &Answer) -> Result<T, Error> {
    let Some(answer) = answer else {
        return Err(Error::new("unexpected end of JSON input"));
    };
    gojson::parse(answer.get().as_bytes()).map_err(|err| Error::new(err.to_string()))
}

impl WorkerBackend {
    /// A connection that the host accepted as this daemon's, for one terminal or for the host itself.
    pub(super) async fn connect(&self, ctx: &CancelCtx, session: &Session) -> Result<Conn, Error> {
        let until = rpc_deadline(ctx);
        let mut conn = dial(ctx, until, &session.socket_path).await?;
        let hello = HelloParams {
            rpc_major: ptyworker::RPC_MAJOR,
            rpc_minor: ptyworker::RPC_MINOR,
            daemon_instance_id: self.cfg.daemon_instance_id.clone(),
            control_token: session.control_token.clone(),
            session_id: session.id.clone(),
            snapshot_format: buildinfo::get().snapshot_format.clone(),
        };
        let call = self.exchange(&mut conn, Some(until), session, "", ptyworker::METHOD_HELLO);
        let answer = accepted(&session.id, call.with(&hello).await?)?;
        let hello: HelloResult =
            decode(&answer).map_err(|err| err.within("decode hello result"))?;
        if hello.rpc_major != ptyworker::RPC_MAJOR {
            return Err(Error::new(format!(
                "worker rpc version incompatible: got={}.{} supported={major}.{}..{major}.{}",
                hello.rpc_major,
                hello.rpc_minor,
                ptyworker::MIN_COMPATIBLE_RPC_MINOR,
                ptyworker::RPC_MINOR,
                major = ptyworker::RPC_MAJOR,
            )));
        }
        if hello.daemon_instance_id != self.cfg.daemon_instance_id || hello.session_id != session.id
        {
            return Err(Error::new("worker identity mismatch"));
        }
        let format = Some(hello.snapshot_format);
        let known = std::mem::replace(&mut session.state.lock().snapshot_format, format.clone());
        if known != format && !session.id.is_empty() {
            self.report_terminal_build(session).await;
        }
        Ok(conn)
    }

    pub(super) fn exchange<'a>(
        &self,
        conn: &'a mut Conn,
        until: Option<Instant>,
        session: &'a Session,
        for_session: &'a str,
        method: &'a str,
    ) -> Exchange<'a> {
        Exchange {
            id: self.next_req_id(method),
            conn,
            until,
            socket: &session.socket_path,
            for_session,
            method,
        }
    }

    /// One call on a connection of its own.
    pub(super) async fn call(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        method: &str,
        params: &impl Serialize,
    ) -> Result<Answer, Error> {
        let (_conn, answer) = self.open_call(ctx, session, method, params).await?;
        Ok(answer)
    }

    pub(super) async fn open_call(
        &self,
        ctx: &CancelCtx,
        session: &Session,
        method: &str,
        params: &impl Serialize,
    ) -> Result<(Conn, Answer), Error> {
        let (ctx, _limit) = with_default_rpc_timeout(ctx);
        let mut conn = self.connect(&ctx, session).await?;
        let exchange = self.exchange(&mut conn, ctx.deadline(), session, "", method);
        let answer = accepted(&session.id, exchange.with(params).await?)?;
        Ok((conn, answer))
    }
}

pub(super) struct Exchange<'a> {
    id: String,
    conn: &'a mut Conn,
    until: Option<Instant>,
    socket: &'a str,
    for_session: &'a str,
    method: &'a str,
}

impl Exchange<'_> {
    pub(super) async fn with(self, params: &impl Serialize) -> Result<ResponseEnvelope, ConnError> {
        let Exchange { id, conn, .. } = self;
        within(self.until, self.socket, async {
            let to = &mut conn.to;
            to.send(&id, self.method, self.for_session, params).await?;
            answer_to(&mut conn.from, &id).await
        })
        .await
    }
}

pub(super) fn with_default_rpc_timeout(
    ctx: &CancelCtx,
) -> (CancelCtx, Option<attn_rt::CancelGuard>) {
    with_rpc_timeout(ctx, DEFAULT_RPC_TIMEOUT)
}

pub(super) fn with_rpc_timeout(
    ctx: &CancelCtx,
    limit: Duration,
) -> (CancelCtx, Option<attn_rt::CancelGuard>) {
    if ctx.deadline().is_some() {
        return (ctx.clone(), None);
    }
    let (ctx, guard) = ctx.with_timeout(limit);
    (ctx, Some(guard))
}

pub(super) fn output_event(event: EventEnvelope) -> Option<OutputEvent> {
    let seq = event.seq.unwrap_or(0);
    Some(match event.event.as_str() {
        ptyworker::EVENT_OUTPUT if !event.data.is_empty() => OutputEvent::Output {
            data: event.data,
            seq,
        },
        ptyworker::EVENT_DESYNC => OutputEvent::Desync {
            reason: event.reason.unwrap_or_default(),
        },
        ptyworker::EVENT_RESIZE => OutputEvent::Resize {
            cols: event.cols?,
            rows: event.rows?,
            xpixel: event.xpixel.unwrap_or(0),
            ypixel: event.ypixel.unwrap_or(0),
        },
        ptyworker::EVENT_KITTY_PLACEMENTS => OutputEvent::Placements {
            seq,
            placements: event.placements,
        },
        _ => return None,
    })
}

pub(super) fn kitty_image(image: KittyImageResult) -> Result<KittyImage, Error> {
    const GO: GeneralPurpose = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
    );
    let id = image.image_id;
    let format = match image.format.as_str() {
        "rgb" => KittyImageFormat::Rgb,
        "rgba" => KittyImageFormat::Rgba,
        "gray_alpha" => KittyImageFormat::GrayAlpha,
        "gray" => KittyImageFormat::Gray,
        other => {
            let format = attn_rt::golang::quote(other);
            return Err(Error::new(format!(
                "kitty image {id} has unknown pixel format {format}"
            )));
        }
    };
    let data = GO
        .decode(image.data)
        .map_err(|err| Error::new(format!("decode kitty image {id} pixels: {err}")))?;
    Ok(KittyImage {
        id,
        width: image.width,
        height: image.height,
        format,
        generation: image.generation,
        data,
    })
}

pub(super) fn observation(event: &EventEnvelope, claim: &str) -> Observation {
    let source = event.state_source.clone().filter(|text| !text.is_empty());
    let clock = clock::process();
    let at = event.state_observed_at.as_deref().and_then(observed_at);
    Observation {
        source: source.unwrap_or_else(|| SOURCE_UNKNOWN.into()),
        claim: claim.into(),
        detail: event.state_detail.clone().unwrap_or_default(),
        at: at.map_or_else(|| clock.wall(), |at| clock.wall_at(at)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nothing_is_sent_after_the_deadline() {
        let mut sent = false;
        #[expect(
            clippy::disallowed_methods,
            reason = "it is a deadline that has passed"
        )]
        let late = within(Some(Instant::now()), "/socket", async {
            sent = true;
            Ok(())
        });
        assert!(late.await.is_err());
        assert!(!sent);
    }
}
