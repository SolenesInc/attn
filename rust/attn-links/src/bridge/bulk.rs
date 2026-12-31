use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use attn_rt::{CancelCtx, CancelGuard};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Mutex, mpsc, oneshot};

use super::conn::Conn;
use super::error::{Error, Kind};
use super::output_credit::{Flow, ended};
use super::transport::{Channel, Requests};

pub(super) const BULK_CHUNK_BYTES: usize = 8 << 10;
pub const BULK_CREDIT: usize = 1024 << 10;
const ACKNOWLEDGMENT: &str = "attn-consumed";

type Sent = oneshot::Receiver<Result<(), Error>>;

/// A channel that carries much, behind everything else on the bridge. Dropping it closes it.
pub struct BulkStream {
    sender: Arc<Sender>,
    writes: mpsc::UnboundedSender<Next>,
    turn: Mutex<()>,
    writing: Option<Writing>,
    _cancel: CancelGuard,
}

/// What the stream's task sends, in the order it was asked. Both ways to write go through it, and so does the end.
enum Next {
    Chunk(Arc<[u8]>, oneshot::Sender<Result<(), Error>>),
    End,
}

/// The chunk of a `poll_write` that has not returned its length yet.
struct Writing {
    chunk: Arc<[u8]>,
    sent: Sent,
}

struct Sender {
    ctx: CancelCtx,
    channel: Channel,
    flow: Flow,
}

impl Conn {
    /// The stream closes when `ctx` ends.
    pub fn bulk(&self, ctx: &CancelCtx, channel: Channel, mut requests: Requests) -> BulkStream {
        let (ctx, cancel) = ctx.with_cancel();
        let window = i64::try_from(BULK_CREDIT).unwrap_or(i64::MAX);
        let sender = Arc::new(Sender {
            ctx,
            channel,
            flow: self.credit().bulk(window),
        });
        let (writes, asked) = mpsc::unbounded_channel();
        let served = sender.clone();
        let started = self.life().go("bridgeBulk", async move {
            let reports = async {
                while let Some(request) = requests.recv().await {
                    if request.name == ACKNOWLEDGMENT
                        && let Ok(count) = request.payload.as_slice().try_into()
                    {
                        served.flow.returned(u32::from_be_bytes(count).into());
                    }
                    request.reply(false);
                }
            };
            let serves = async {
                tokio::select! {
                    () = reports => {}
                    () = served.send(asked) => {}
                }
            };
            let _ = served.ctx.wait(serves).await;
            served.close();
        });
        if !started {
            sender.close();
        }
        BulkStream {
            sender,
            writes,
            turn: Mutex::default(),
            writing: None,
            _cancel: cancel,
        }
    }
}

impl Sender {
    async fn send(&self, mut asked: mpsc::UnboundedReceiver<Next>) {
        while let Some(next) = asked.recv().await {
            let (chunk, tell) = match next {
                Next::Chunk(chunk, tell) => (chunk, tell),
                Next::End => {
                    self.channel.close_write();
                    continue;
                }
            };
            let sent = self.send_chunk(&chunk).await;
            let failed = sent.is_err();
            if failed {
                self.close();
            }
            let _ = tell.send(sent);
            if failed {
                return;
            }
        }
    }

    async fn send_chunk(&self, chunk: &[u8]) -> Result<(), Error> {
        self.flow.reserve(chunk.len()).await?;
        self.flow.write(chunk, &self.channel).await
    }

    /// Ends a write that waits for credit too, which nobody will give it any more.
    fn close(&self) {
        self.ctx.cancel();
        self.channel.close();
        self.flow.close();
    }

    fn read(&self, count: usize) {
        if count > 0 {
            let count = u32::try_from(count).unwrap_or(u32::MAX);
            self.channel.tell(ACKNOWLEDGMENT, &count.to_be_bytes());
        }
    }
}

impl BulkStream {
    pub async fn read(&self, to: &mut [u8]) -> Result<usize, Error> {
        let count = self.sender.channel.read(to).await?;
        self.sender.read(count);
        Ok(count)
    }

    pub async fn write(&self, data: &[u8]) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        for chunk in data.chunks(BULK_CHUNK_BYTES) {
            self.submit(chunk.into())
                .await
                .unwrap_or_else(|_| Err(ended()))?;
        }
        Ok(())
    }

    /// The peer reads the end after what was written.
    pub fn close_write(&self) {
        let _ = self.writes.send(Next::End);
    }

    fn submit(&self, chunk: Arc<[u8]>) -> Sent {
        let (tell, sent) = oneshot::channel();
        let _ = self.writes.send(Next::Chunk(chunk, tell));
        sent
    }

    pub fn close(&self) {
        self.sender.close();
    }
}

impl Drop for BulkStream {
    fn drop(&mut self) {
        self.close();
    }
}

fn as_io(err: Error) -> io::Error {
    let kind = match err.kind() {
        Kind::Closed | Kind::Eof | Kind::UnexpectedEof => io::ErrorKind::BrokenPipe,
        Kind::Timeout => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, err)
}

impl AsyncRead for BulkStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        to: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let read = self.sender.channel.poll_read(cx, to.initialize_unfilled());
        let count = ready!(read).map_err(as_io)?;
        to.advance(count);
        self.sender.read(count);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for BulkStream {
    /// Returns once the chunk is on its way. Whoever asks again after a wait may bring more, but starts with the same bytes.
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        if let Some(Writing { chunk, .. }) = &self.writing {
            let same = data.starts_with(chunk).then_some(chunk.len());
            ready!(self.as_mut().poll_flush(cx))?;
            if let Some(count) = same {
                return Poll::Ready(Ok(count));
            }
        }
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let chunk: Arc<[u8]> = data[..data.len().min(BULK_CHUNK_BYTES)].into();
        let (count, sent) = (chunk.len(), self.submit(chunk.clone()));
        self.writing = Some(Writing { chunk, sent });
        self.poll_flush(cx).map_ok(|()| count)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some(Writing { sent, .. }) = &mut self.writing {
            let sent = ready!(Pin::new(sent).poll(cx));
            self.writing = None;
            sent.unwrap_or_else(|_| Err(ended())).map_err(as_io)?;
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.as_mut().poll_flush(cx))?;
        self.close_write();
        Poll::Ready(Ok(()))
    }
}
