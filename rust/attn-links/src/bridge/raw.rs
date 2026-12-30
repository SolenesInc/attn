use std::io;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio_util::sync::CancellationToken;

use super::error::Error;

/// The connection under a bridge: a socket, or the pipes of an ssh. Dropping it closes it.
pub struct Raw {
    pub(super) read: Box<dyn AsyncRead + Send + Unpin>,
    pub(super) write: Box<dyn AsyncWrite + Send + Unpin>,
    pub(super) remote: String,
    pub(super) control: RawControl,
    _open: Arc<CloseOnDrop>,
}

struct CloseOnDrop(RawControl);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Ends the reads and writes of a connection, from wherever they wait.
#[derive(Clone, Default)]
pub struct RawControl {
    closed: CancellationToken,
    expired: CancellationToken,
}

impl RawControl {
    pub fn close(&self) {
        self.closed.cancel();
    }

    /// Whoever owns what lies behind the connection, such as an ssh, ends it here.
    pub async fn closed(&self) {
        self.closed.cancelled().await;
    }

    pub(super) fn expire(&self) {
        self.expired.cancel();
    }

    pub(super) async fn io<T>(
        &self,
        waits: impl Future<Output = io::Result<T>>,
    ) -> Result<T, Error> {
        tokio::select! {
            biased;
            () = self.closed.cancelled() => Err(Error::of(
                super::error::Kind::Closed,
                "use of closed network connection",
            )),
            () = self.expired.cancelled() => Err(Error::timeout()),
            done = waits => done.map_err(Error::from),
        }
    }
}

impl Raw {
    pub fn new(
        read: impl AsyncRead + Send + Unpin + 'static,
        write: impl AsyncWrite + Send + Unpin + 'static,
        remote: impl Into<String>,
    ) -> Raw {
        let control = RawControl::default();
        Raw {
            read: Box::new(read),
            write: Box::new(write),
            remote: remote.into(),
            _open: Arc::new(CloseOnDrop(control.clone())),
            control,
        }
    }

    pub fn unix(stream: UnixStream) -> Raw {
        let remote = stream.peer_addr().ok();
        let remote = remote.and_then(|at| at.as_pathname().map(|path| path.display().to_string()));
        let (read, write) = stream.into_split();
        Raw::new(read, write, remote.unwrap_or_else(|| "@".into()))
    }

    pub fn control(&self) -> RawControl {
        self.control.clone()
    }

    pub fn remote(&self) -> &str {
        &self.remote
    }

    /// Fails with an end of the file when the peer sends less.
    pub async fn read_exact(&mut self, to: &mut [u8]) -> Result<(), Error> {
        let mut at = 0;
        while at < to.len() {
            let read = self.control.io(self.read.read(&mut to[at..])).await?;
            if read == 0 && at == 0 {
                return Err(Error::eof());
            }
            if read == 0 {
                return Err(Error::unexpected_eof());
            }
            at += read;
        }
        Ok(())
    }

    /// None at the end of what the peer sends.
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let mut chunk = vec![0; 32 << 10];
        let count = self.control.io(self.read.read(&mut chunk)).await?;
        chunk.truncate(count);
        Ok((count > 0).then_some(chunk))
    }

    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        self.control.io(self.write.write_all(data)).await
    }

    /// Tells the peer that no more comes. What it still sends can be read.
    pub async fn close_write(&mut self) -> Result<(), Error> {
        self.control.io(self.write.shutdown()).await
    }

    /// Puts bytes back in front of what is still to read.
    pub fn unread(self, bytes: Vec<u8>) -> Raw {
        let read = io::Cursor::new(bytes).chain(self.read);
        Raw {
            read: Box::new(read),
            ..self
        }
    }
}
