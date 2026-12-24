use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use attn_rt::{BoxFuture, CancelCtx, CancelGuard};
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::conn::Conn;
use super::error::{Error, Kind};
use super::output_credit::{Flow, ended};
use super::transport::{Channel, Requests};

pub(super) const BULK_CHUNK_BYTES: usize = 8 << 10;
pub const BULK_CREDIT: usize = 1024 << 10;
const ACKNOWLEDGMENT: &str = "attn-consumed";

/// A channel that carries much, behind everything else on the bridge. Dropping it closes it.
pub struct BulkStream {
    sender: Arc<Sender>,
    writing: Mutex<Option<BoxFuture<Result<usize, Error>>>>,
    _cancel: CancelGuard,
}

struct Sender {
    ctx: CancelCtx,
    channel: Channel,
    flow: Flow,
    turn: tokio::sync::Mutex<()>,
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
            turn: tokio::sync::Mutex::default(),
        });
        let reported = sender.clone();
        let started = self.life().go("bridgeBulk", async move {
            let reports = async {
                while let Some(request) = requests.recv().await {
                    if request.name == ACKNOWLEDGMENT
                        && let Ok(count) = request.payload.as_slice().try_into()
                    {
                        reported.flow.returned(u32::from_be_bytes(count).into());
                    }
                    request.reply(false);
                }
            };
            let _ = reported.ctx.wait(reports).await;
            reported.close();
        });
        if !started {
            sender.close();
        }
        BulkStream {
            sender,
            writing: Mutex::new(None),
            _cancel: cancel,
        }
    }
}

impl Sender {
    async fn write(&self, data: &[u8]) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        for chunk in data.chunks(BULK_CHUNK_BYTES) {
            let sends = async {
                self.flow.reserve(chunk.len()).await?;
                self.flow.write(chunk, &self.channel).await
            };
            let sent = self.ctx.wait(sends).await;
            if let Err(err) = sent.unwrap_or_else(|_| Err(ended())) {
                self.close();
                return Err(err);
            }
        }
        Ok(())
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
        self.sender.write(data).await
    }

    pub fn close_write(&self) {
        self.sender.channel.close_write();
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
        Kind::Closed => io::ErrorKind::BrokenPipe,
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
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        ready!(self.as_mut().poll_flush(cx))?;
        let chunk = data[..data.len().min(BULK_CHUNK_BYTES)].to_vec();
        let (count, sender) = (chunk.len(), self.sender.clone());
        *self.writing.get_mut() = Some(Box::pin(async move {
            sender.write(&chunk).await.map(|()| count)
        }));
        match self.as_mut().poll_flush(cx) {
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
            _ => Poll::Ready(Ok(count)),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let held = self.writing.get_mut();
        if let Some(writing) = held {
            let written = ready!(writing.as_mut().poll(cx));
            *held = None;
            written.map_err(as_io)?;
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.as_mut().poll_flush(cx))?;
        self.close_write();
        Poll::Ready(Ok(()))
    }
}
