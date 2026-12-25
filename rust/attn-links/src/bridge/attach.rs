use std::sync::Arc;

use attn_rt::{BoxFuture, CancelCtx, gojson};
use attn_terminals::ptybackend::{AttachInfo, AttachOptions, OutputEvent};
use serde::Serialize;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::conn::{Conn, line, write_line};
use super::error::Error;
use super::lines::Lines;
use super::output_credit::Flow;
use super::output_frame::{Info, encode_output_event, read_output_event};
use super::transport::{Channel, NewChannel, RejectReason};

pub const ATTACH_CHANNEL: &str = "attach";

#[derive(Clone, Debug, Default)]
pub struct AttachRequest {
    pub terminal: String,
    pub subscriber: String,
    pub options: AttachOptions,
}

gojson::from_json! {
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Asked {
        terminal: String,
        subscriber: String,
        options: Options,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Options {
        omit_replay: bool,
    }
}
gojson::to_json!(Asked, Options);

/// A terminal of the peer. Each event has to be acknowledged before the next one comes, and dropping it hangs up.
pub struct Attached {
    pub info: AttachInfo,
    pub events: mpsc::Receiver<OutputEvent>,
    pub stream: AttachStream,
}

pub struct AttachStream {
    channel: Arc<Channel>,
    done: CancellationToken,
    acknowledged: Arc<Notify>,
}

impl AttachStream {
    /// The event has been passed on, so the peer may send as much again.
    pub fn acknowledge(&self) {
        self.acknowledged.notify_one();
    }

    pub fn close(&self) {
        self.done.cancel();
        self.channel.close();
    }
}

impl Drop for AttachStream {
    fn drop(&mut self) {
        self.close();
    }
}

/// A terminal of this machine, opened for the peer.
pub struct Opened {
    pub info: AttachInfo,
    pub events: mpsc::Receiver<OutputEvent>,
    /// Runs once the peer has left.
    pub close: BoxFuture<()>,
}

impl Conn {
    pub async fn attach(&self, ctx: &CancelCtx, request: AttachRequest) -> Result<Attached, Error> {
        let asked = Asked {
            terminal: request.terminal,
            subscriber: request.subscriber,
            options: Options {
                omit_replay: request.options.omit_replay,
            },
        };
        let (channel, _) = self.open(ctx, ATTACH_CHANNEL, &line(&asked)?).await?;
        let channel = Arc::new(channel);
        let mut lines = Lines::new(channel.clone());
        let info = ctx.wait(lines.next()).await??;
        let info: Info = gojson::parse(&info).map_err(|err| Error::new(err.to_string()))?;
        let (publish, events) = mpsc::channel(1);
        let stream = AttachStream {
            channel: channel.clone(),
            done: CancellationToken::new(),
            acknowledged: Arc::default(),
        };
        let (done, acknowledged) = (stream.done.clone(), stream.acknowledged.clone());
        self.life().go("bridgeAttach", async move {
            tokio::select! {
                _ = deliver(&channel, lines, publish, &acknowledged) => {}
                () = done.cancelled() => {}
            }
            channel.close();
        });
        Ok(Attached {
            info: info.into(),
            events,
            stream,
        })
    }

    /// Shows a terminal of this machine to the peer until either side leaves.
    pub async fn serve_attach<F: Future<Output = Result<Opened, String>>>(
        &self,
        parent: &CancelCtx,
        incoming: NewChannel,
        open: impl FnOnce(AttachRequest) -> F,
    ) -> Result<(), Error> {
        let opened = match gojson::parse::<Asked>(incoming.header()) {
            Err(err) => Err(err.to_string()),
            Ok(asked) => {
                let options = AttachOptions {
                    omit_replay: asked.options.omit_replay,
                };
                open(AttachRequest {
                    terminal: asked.terminal,
                    subscriber: asked.subscriber,
                    options,
                })
                .await
            }
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(why) => {
                incoming.reject(RejectReason::Prohibited, why.clone());
                return Err(Error::new(why));
            }
        };
        let (channel, _) = incoming.accept();
        let channel = Arc::new(channel);
        let flow = self.credit().terminal();
        let shown = tokio::select! {
            shown = show(&channel, &flow, opened.info, opened.events) => shown,
            () = take_acknowledgments(channel.clone(), &flow) => Ok(()),
            _ = parent.done() => Ok(()),
        };
        channel.close();
        drop(flow);
        opened.close.await;
        shown
    }
}

async fn deliver(
    channel: &Channel,
    mut lines: Lines,
    publish: mpsc::Sender<OutputEvent>,
    acknowledged: &Notify,
) -> Result<(), Error> {
    loop {
        let (event, bytes) = read_output_event(&mut lines).await?;
        let last = matches!(event, Some(OutputEvent::Desync { .. }));
        if let Some(event) = event {
            if publish.send(event).await.is_err() {
                return Ok(());
            }
            acknowledged.notified().await;
        }
        let _ = write_line(channel, &bytes).await;
        if last {
            return Ok(());
        }
    }
}

async fn show(
    channel: &Channel,
    flow: &Flow,
    info: AttachInfo,
    mut events: mpsc::Receiver<OutputEvent>,
) -> Result<(), Error> {
    write_line(channel, &Info::from(info)).await?;
    while let Some(event) = events.recv().await {
        let last = matches!(event, OutputEvent::Desync { .. });
        if last {
            flow.reserve(0).await?;
        }
        let frame = encode_output_event(event)?;
        flow.reserve(frame.len()).await?;
        flow.write(&frame, channel).await?;
        if last {
            break;
        }
    }
    Ok(())
}

async fn take_acknowledgments(channel: Arc<Channel>, flow: &Flow) {
    let mut lines = Lines::new(channel);
    while let Ok(line) = lines.next().await {
        match gojson::parse(&line) {
            Ok(bytes) => flow.returned(bytes),
            Err(_) => return,
        }
    }
}
