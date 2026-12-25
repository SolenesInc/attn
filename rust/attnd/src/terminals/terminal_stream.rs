//! The output of a terminal, wherever it runs.

use std::sync::Arc;

use attn_links::bridge::{ATTACH_CHANNEL, AttachRequest, AttachStream, Attached, Opened};
use attn_rt::CancelCtx;
use attn_terminals::ptybackend::{AttachInfo, AttachOptions, Error, Kind, OutputEvent, Stream};
use tokio::sync::mpsc;

use crate::daemon::{Daemon, End, Features};

/// What a client that shows a terminal holds of it. Dropping it hangs up.
pub enum TerminalStream {
    Here(Stream),
    Away(AttachStream),
}

pub type Shown = (AttachInfo, TerminalStream, mpsc::Receiver<OutputEvent>);

impl TerminalStream {
    /// The event has been passed on, so that another machine may send as much again.
    pub fn acknowledge(&self) {
        if let TerminalStream::Away(stream) = self {
            stream.acknowledge();
        }
    }

    pub async fn close(&self) {
        match self {
            TerminalStream::Here(stream) => stream.close().await,
            TerminalStream::Away(stream) => stream.close(),
        }
    }
}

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

/// Keeps apart from every other error that the machine does not know the terminal.
fn terminal_bridge_error(err: attn_links::bridge::Error) -> Error {
    let unknown = err
        .call_rejected()
        .is_some_and(|rejected| rejected.reason.contains(Kind::SessionNotFound.says()));
    match unknown {
        true => Error::says(Kind::SessionNotFound, &err.to_string()),
        false => Error::new(err.to_string()),
    }
}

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
    ) -> Result<Opened, String> {
        self.recovered().await?;
        let AttachRequest {
            terminal,
            subscriber,
            options,
        } = asked;
        let attached = self.backend.attach(ctx, &terminal, &subscriber, options);
        let (info, stream, source) = attached.await.map_err(|err| err.to_string())?;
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
