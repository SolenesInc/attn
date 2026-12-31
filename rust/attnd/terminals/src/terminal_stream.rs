//! The output of a terminal, wherever it runs.

use std::sync::Arc;

use attn_links::bridge::{
    ATTACH_CHANNEL, AttachRequest, Attached, CallErrorCode, CallRejected, Opened, Unanswerable,
};
use attn_rt::CancelCtx;
use attn_terminals::ptybackend::{AttachOptions, Error, Kind, OutputEvent};
use tokio::sync::mpsc;

use crate::prelude::*;
use attnd_base::terminals::terminal_stream::Shown;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::terminals::terminal_stream::TerminalStream;

pub fn register(f: &mut Features) {
    f.bridge_channel(
        End::Outpost,
        ATTACH_CHANNEL,
        |d, conn, incoming| async move {
            let (serving, home) = (d.clone(), conn.clone());
            d.serve_outpost_channel(
                &conn,
                incoming,
                "bridgeAttach",
                |ctx, incoming| async move {
                    let open = |asked| serving.open_for_home(&ctx, asked);
                    if let Err(err) = home.serve_attach(&ctx, incoming, open).await {
                        serving.logf(&format!("outpost attach: {err}"));
                    }
                },
            );
        },
    );
}

/// Keeps apart from every other error that the machine does not know the terminal or failed transiently.
fn terminal_bridge_error(err: attn_links::bridge::Error) -> Error {
    if err
        .call_rejected()
        .is_some_and(CallRejected::is_session_not_found)
    {
        return Error::says(Kind::SessionNotFound, &err.to_string());
    }
    let transient = err.call_rejected().is_some_and(CallRejected::transient)
        || matches!(
            err.kind(),
            attn_links::bridge::Kind::Timeout
                | attn_links::bridge::Kind::Closed
                | attn_links::bridge::Kind::Eof
                | attn_links::bridge::Kind::UnexpectedEof
                | attn_links::bridge::Kind::ConnectionRefused
        );
    match transient {
        true => Error::of(Kind::BrokenConnection).reworded(err.to_string()),
        false => Error::new(err.to_string()),
    }
}

#[methods]
impl Daemon {
    /// Shows a terminal on the machine that runs its session.
    pub async fn attach_terminal(
        &self,
        ctx: &CancelCtx,
        terminal: &str,
        subscriber: &str,
        options: AttachOptions,
    ) -> Result<Shown, Error> {
        let owner = self.terminals.owner(terminal).unwrap_or_default();
        let host = self.session_host(&owner).await;
        if host.is_empty() {
            let attached = self
                .backend
                .attach(ctx, terminal, subscriber, options)
                .await;
            let (info, stream, events) = attached?;
            return Ok((info, TerminalStream::Here(stream), events));
        }
        let conn = self.outpost_conn(&host).await;
        let conn = conn.map_err(|err| Error::new(err.to_string()))?;
        let request = AttachRequest {
            terminal: terminal.into(),
            subscriber: subscriber.into(),
            options,
        };
        let attached = conn.attach(ctx, request).await;
        let Attached {
            info,
            events,
            stream,
        } = attached.map_err(terminal_bridge_error)?;
        Ok((info, TerminalStream::Away(stream), events))
    }

    async fn open_for_home(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: AttachRequest,
    ) -> Result<Opened, Unanswerable> {
        let other = |reason: String| Unanswerable {
            reason,
            error_code: Some(CallErrorCode::Other),
            failure: None,
        };
        self.recovered().await.map_err(other)?;
        let AttachRequest {
            terminal,
            subscriber,
            options,
        } = asked;
        let attached = self.backend.attach(ctx, &terminal, &subscriber, options);
        let (info, stream, source) = attached.await.map_err(|err| Unanswerable {
            reason: err.to_string(),
            error_code: Some(if err.is(Kind::SessionNotFound) {
                CallErrorCode::SessionNotFound
            } else if err.is_attach_retryable() {
                CallErrorCode::Transient
            } else {
                CallErrorCode::Other
            }),
            failure: None,
        })?;
        let stream = Arc::new(stream);
        let (events, received) = mpsc::channel(1);
        let (d, watched, watching) = (self.clone(), stream.clone(), self.life.ctx().clone());
        let watches = self.life.go("watchTerminalStream", async move {
            d.watch_terminal_stream(&watching, &terminal, source, events)
                .await;
            watched.close().await;
        });
        if !watches {
            stream.close().await;
        }
        Ok(Opened {
            info,
            events: received,
            close: Box::pin(async move { stream.close().await }),
        })
    }

    /// Passes the output on. Output that ends while the terminal runs on is said to, so that the home attaches again.
    async fn watch_terminal_stream(
        &self,
        ctx: &CancelCtx,
        terminal: &str,
        mut source: mpsc::Receiver<OutputEvent>,
        events: mpsc::Sender<OutputEvent>,
    ) {
        while let Some(event) = source.recv().await {
            let last = matches!(event, OutputEvent::Desync { .. });
            let sent = ctx.wait(events.send(event)).await;
            if last || !matches!(sent, Ok(Ok(()))) {
                return;
            }
        }
        if ctx.err().is_none() && !events.is_closed() && self.terminal_needs_resync(terminal).await
        {
            let reason = "runtime_stream_ended".into();
            let _ = ctx.wait(events.send(OutputEvent::Desync { reason })).await;
        }
    }
}
