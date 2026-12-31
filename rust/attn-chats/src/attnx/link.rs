//! One connection to the attnx server of a profile, with a line for each message.

use std::io;
use std::sync::Arc;

use attn_rt::{CancelCtx, CancelGuard, Lifetime};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub(super) struct Link {
    lines: UnboundedSender<String>,
    open: CancelCtx,
    closing: CancelGuard,
}

impl Link {
    /// Hands each line that the server writes to `got`, in order, until either side ends.
    pub(super) async fn connect(
        life: &Lifetime,
        socket: &str,
        got: impl Fn(&Arc<Link>, &[u8]) + Send + Sync + 'static,
    ) -> io::Result<Arc<Link>> {
        let (reads, writes) = UnixStream::connect(socket).await?.into_split();
        let (lines, waiting) = unbounded_channel();
        let (open, closing) = life.ctx().with_cancel();
        let link = Arc::new(Link {
            lines,
            open,
            closing,
        });
        let (reader, writer) = (link.clone(), link.open.clone());
        let started = life.go("attnxServerRead", async move {
            let _ = reader.open.wait(read(&reader, reads, got)).await;
            reader.close();
        }) && life.go("attnxServerWrite", write(writer, writes, waiting));
        match started {
            true => Ok(link),
            false => Err(io::ErrorKind::ConnectionAborted.into()),
        }
    }

    /// A line to a server that is gone goes nowhere. Who waits for its answer watches `gone`.
    pub(super) fn send(&self, line: String) {
        let _ = self.lines.send(line);
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.err().is_none()
    }

    pub(super) async fn gone(&self) {
        self.open.done().await;
    }

    pub(super) fn close(&self) {
        self.closing.cancel();
    }
}

async fn read(link: &Arc<Link>, reads: OwnedReadHalf, got: impl Fn(&Arc<Link>, &[u8])) {
    let mut reads = BufReader::new(reads);
    let mut line = Vec::new();
    while reads.read_until(b'\n', &mut line).await.is_ok() && line.ends_with(b"\n") {
        got(link, &line[..line.len() - 1]);
        line.clear();
    }
}

async fn write(
    open: CancelCtx,
    mut writes: OwnedWriteHalf,
    mut waiting: UnboundedReceiver<String>,
) {
    let writing = async {
        while let Some(mut line) = waiting.recv().await {
            line.push('\n');
            if writes.write_all(line.as_bytes()).await.is_err() {
                return;
            }
        }
    };
    let _ = open.wait(writing).await;
}
