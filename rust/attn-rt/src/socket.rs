use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};

use crate::receive::{Host, refuse_frame};
use crate::{CancelCtx, Lifetime, files};

const STOPPING: &str = "the daemon is stopping; retry once it is back";
// Not measured: a failing accept, such as one out of file descriptors, waits this long before the next.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

pub struct Limits {
    pub frame_bytes: usize,
    /// How long after a stop an answer may still take to write.
    pub write_after_stop: Duration,
    /// Awaited after a frame is read and admitted, for a pause point.
    pub on_admitted: fn() -> crate::BoxFuture<()>,
}

/// One caller's connection. A stop gives each write a last limit, and otherwise a write waits for the caller.
pub struct Conn {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    life: Lifetime,
    write_after_stop: Duration,
}

/// The side of a connection that answers, while something else reads what the caller still sends.
pub struct Answers<'a> {
    writer: &'a mut OwnedWriteHalf,
    life: &'a Lifetime,
    write_after_stop: Duration,
}

impl Answers<'_> {
    #[expect(clippy::disallowed_methods, reason = "it limits a write to a socket")]
    pub async fn write(&mut self, line: &[u8]) -> io::Result<()> {
        let stopped = async {
            self.life.done().cancelled().await;
            tokio::time::sleep(self.write_after_stop).await;
        };
        tokio::select! {
            biased;
            written = self.writer.write_all(line) => written,
            () = stopped => Err(io::ErrorKind::TimedOut.into()),
        }
    }
}

impl Conn {
    pub async fn send(&mut self, answer: &(impl Serialize + Sync)) -> io::Result<()> {
        let mut line = serde_json::to_vec(answer)?;
        line.push(b'\n');
        self.sides().1.write(&line).await
    }

    /// What the caller still sends, and the answers to it, for a command that another machine runs.
    pub fn sides(&mut self) -> (&mut BufReader<OwnedReadHalf>, Answers<'_>) {
        let answers = Answers {
            writer: &mut self.writer,
            life: &self.life,
            write_after_stop: self.write_after_stop,
        };
        (&mut self.reader, answers)
    }

    /// The two sides, for a command that reads and writes at the same time. It ends its writes at a stop itself.
    pub fn into_halves(self) -> (BufReader<OwnedReadHalf>, OwnedWriteHalf) {
        (self.reader, self.writer)
    }

    /// Returns once the caller has closed its side, dropping whatever it still sends.
    pub async fn hung_up(&mut self) {
        let _ = tokio::io::copy(&mut self.reader, &mut tokio::io::sink()).await;
    }
}

struct FrameEnd {
    depth: usize,
    in_string: bool,
    escaped: bool,
}

impl FrameEnd {
    /// A frame is one JSON object and ends with its brace, whatever follows it.
    fn reached(&mut self, byte: u8) -> io::Result<bool> {
        match byte {
            _ if self.escaped => self.escaped = false,
            b'\\' if self.in_string => self.escaped = true,
            b'"' if self.depth > 0 => self.in_string = !self.in_string,
            _ if self.in_string => {}
            b'{' => self.depth += 1,
            b'}' if self.depth > 0 => {
                self.depth -= 1;
                return Ok(self.depth == 0);
            }
            b' ' | b'\t' | b'\r' | b'\n' => {}
            _ if self.depth == 0 => {
                return Err(io::Error::other(
                    "initial socket frame must be a JSON object",
                ));
            }
            _ => {}
        }
        Ok(false)
    }
}

async fn read_frame(reader: &mut BufReader<OwnedReadHalf>, limit: usize) -> io::Result<Vec<u8>> {
    let mut frame = Vec::new();
    let mut end = FrameEnd {
        depth: 0,
        in_string: false,
        escaped: false,
    };
    loop {
        let read = reader.fill_buf().await?;
        if read.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for (at, byte) in read.iter().enumerate() {
            if frame.len() + at >= limit {
                return Err(io::Error::other(format!(
                    "initial socket frame: max_socket_frame_bytes={limit}, asked for more than {limit} bytes"
                )));
            }
            if end.reached(*byte)? {
                frame.extend_from_slice(&read[..=at]);
                reader.consume(at + 1);
                return Ok(frame);
            }
        }
        frame.extend_from_slice(read);
        let taken = read.len();
        reader.consume(taken);
    }
}

/// The socket appears at its path already listening, so whoever sees the file can connect.
pub async fn listen_atomically(path: &Path) -> io::Result<UnixListener> {
    let staging = std::path::PathBuf::from(format!("{}.listen", path.display()));
    let (binding, target) = (staging.clone(), path.to_path_buf());
    files::run(move |fs| fs.remove_file(&binding)).await.ok();
    let listener = UnixListener::bind(&staging)?;
    files::run(move |fs| {
        fs.set_permissions(
            &staging,
            std::os::unix::fs::PermissionsExt::from_mode(0o600),
        )?;
        fs.rename(&staging, target)
    })
    .await?;
    Ok(listener)
}

/// Listens at the path. Who connects before `serve` waits for it.
pub async fn bind(path: &Path) -> Result<UnixListener, String> {
    listen_atomically(path)
        .await
        .map_err(|err| format!("listen on {}: {err}", path.display()))
}

/// Serves until the lifetime ends. `connections` outlives it, so a command admitted before the stop is answered.
#[expect(
    clippy::disallowed_methods,
    reason = "it paces retries of a socket that refuses to accept"
)]
pub fn serve<D: Host>(d: &Arc<D>, listener: UnixListener, connections: &Lifetime, limits: Limits) {
    let (serving, connections, limits) = (d.clone(), connections.clone(), Arc::new(limits));
    d.life().go("serveSocket", async move {
        loop {
            let accepted = tokio::select! {
                biased;
                () = serving.life().done().cancelled() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, _)) => {
                    connections.go("handleConnection", {
                        let (d, limits) = (serving.clone(), limits.clone());
                        async move {
                            let ctx = d.life().ctx().clone();
                            handle_connection(&d, &ctx, conn, &limits).await;
                        }
                    });
                }
                Err(err) => {
                    serving.logf(&format!("socket accept error: {err}"));
                    tokio::time::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    });
}

/// A stop interrupts the read of a command and refuses one read after it. A command it admitted finishes and answers.
pub async fn handle_connection<D: Host>(
    d: &Arc<D>,
    ctx: &CancelCtx,
    conn: UnixStream,
    limits: &Limits,
) {
    let (reading, writer) = conn.into_split();
    let mut conn = Conn {
        reader: BufReader::new(reading),
        writer,
        life: d.life().clone(),
        write_after_stop: limits.write_after_stop,
    };
    let frame = match ctx
        .wait(read_frame(&mut conn.reader, limits.frame_bytes))
        .await
    {
        Err(_) => return refuse_frame(&mut conn, STOPPING).await,
        Ok(Err(err)) if err.kind() == io::ErrorKind::UnexpectedEof => return,
        Ok(Err(err)) => return refuse_frame(&mut conn, &err.to_string()).await,
        Ok(Ok(frame)) => frame,
    };
    let Some(mut conn) = d.converse(&frame, conn).await else {
        return;
    };
    let Some(_held) = d.life().hold("handleConnection") else {
        return refuse_frame(&mut conn, STOPPING).await;
    };
    (limits.on_admitted)().await;
    d.commands().receive_socket(d, ctx, &frame, conn).await;
}
