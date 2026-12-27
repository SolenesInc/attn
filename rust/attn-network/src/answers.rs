//! Serving the requests of one connection, and what follows an answer.

use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use attn_rt::{BoxFuture, Lifetime};
use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::OwnedMutexGuard;

/// A body that fails ends the connection, so the client sees that the answer was cut short.
pub type HttpBody = UnsyncBoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>;

pub fn answer(status: StatusCode, body: impl Into<Bytes>) -> Response<HttpBody> {
    let body = Full::new(body.into()).map_err(|never| match never {});
    let mut response = Response::new(body.boxed_unsync());
    *response.status_mut() = status;
    response
}

/// Work that starts when this is dropped, unless the daemon has ended.
struct Follow {
    life: Lifetime,
    work: Option<BoxFuture<()>>,
    turn: Option<OwnedMutexGuard<()>>,
}

impl Drop for Follow {
    fn drop(&mut self) {
        let (work, turn) = (self.work.take(), self.turn.take());
        if let Some(work) = work {
            self.life.go("after an answer", async move {
                work.await;
                drop(turn);
            });
        }
    }
}

#[derive(Clone)]
struct RunsAfter(Arc<Mutex<Option<Follow>>>);

/// Starts the work once the whole answer is on the wire, or once nobody can get it anymore. The next request of the
/// connection waits for it.
pub fn runs_after(
    life: &Lifetime,
    mut response: Response<HttpBody>,
    work: BoxFuture<()>,
) -> Response<HttpBody> {
    let follow = Follow {
        life: life.clone(),
        work: Some(work),
        turn: None,
    };
    let follow = RunsAfter(Arc::new(Mutex::new(Some(follow))));
    response.extensions_mut().insert(follow);
    response
}

/// Answers the requests of a connection until it ends.
pub async fn serve_answers<C, A, F>(conn: C, answer: A)
where
    C: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    A: Fn(Request<Incoming>) -> F,
    F: Future<Output = Response<HttpBody>>,
{
    let follows = Arc::new(Mutex::new(None));
    let conn = Answering {
        conn,
        follows: follows.clone(),
    };
    let turns = Arc::new(tokio::sync::Mutex::new(()));
    let service = hyper::service::service_fn(|request| {
        let (follows, turns, answer) = (follows.clone(), turns.clone(), &answer);
        async move {
            let turn = turns.lock_owned().await;
            let mut response = answer(request).await;
            if let Some(RunsAfter(follow)) = response.extensions_mut().remove() {
                let mut follow = follow.lock().take();
                if let Some(follow) = &mut follow {
                    follow.turn = Some(turn);
                }
                *follows.lock() = follow;
            }
            Ok::<_, Infallible>(response)
        }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(conn), service)
        .with_upgrades()
        .await;
}

struct Answering<C> {
    conn: C,
    follows: Arc<Mutex<Option<Follow>>>,
}

impl<C: AsyncRead + Unpin> AsyncRead for Answering<C> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        to: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.conn).poll_read(cx, to)
    }
}

impl<C: AsyncWrite + Unpin> AsyncWrite for Answering<C> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        from: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.conn).poll_write(cx, from)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        from: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.conn).poll_write_vectored(cx, from)
    }

    fn is_write_vectored(&self) -> bool {
        self.conn.is_write_vectored()
    }

    /// The server flushes the connection once it has written all of an answer.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let flushed = ready!(Pin::new(&mut self.conn).poll_flush(cx));
        drop(self.follows.lock().take());
        Poll::Ready(flushed)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.conn).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
    use tokio::sync::Notify;

    use super::*;

    const WIRE_BYTES: usize = 64;
    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nhost: attn\r\n\r\n";

    struct Asked {
        client: DuplexStream,
        started: Arc<Notify>,
        finish: Arc<Notify>,
    }

    impl Asked {
        /// Asks over a wire that holds less than an answer.
        async fn new() -> Asked {
            let (client, server) = duplex(WIRE_BYTES);
            let (started, finish) = <(Arc<Notify>, Arc<Notify>)>::default();
            let life = Lifetime::new();
            let (starts, finishes, serving) = (started.clone(), finish.clone(), life.clone());
            let answers = serve_answers(server, move |_| {
                let (life, starts, finishes) = (serving.clone(), starts.clone(), finishes.clone());
                async move {
                    let answer = answer(StatusCode::OK, vec![b'x'; 10 * WIRE_BYTES]);
                    let work = async move {
                        starts.notify_one();
                        finishes.notified().await;
                    };
                    runs_after(&life, answer, Box::pin(work))
                }
            });
            life.go("serving", answers);
            let mut asked = Asked {
                client,
                started,
                finish,
            };
            asked.ask().await;
            asked
        }

        async fn ask(&mut self) {
            self.client.write_all(REQUEST).await.unwrap();
        }

        async fn read_answer(&mut self) {
            let mut read = Vec::new();
            while !read.ends_with(&[b'x'; 10 * WIRE_BYTES]) {
                read.push(self.client.read_u8().await.unwrap());
            }
        }

        fn has_started(&self) -> bool {
            self.started.notified().now_or_never().is_some()
        }
    }

    #[tokio::test]
    async fn work_that_follows_an_answer_waits_until_all_of_it_is_written() {
        let mut asked = Asked::new().await;
        asked.client.read_u8().await.unwrap();
        assert!(!asked.has_started());
        asked.read_answer().await;
        asked.started.notified().await;
    }

    #[tokio::test]
    async fn work_that_follows_an_answer_runs_when_nobody_reads_it() {
        let mut asked = Asked::new().await;
        asked.client.read_u8().await.unwrap();
        drop(asked.client);
        asked.started.notified().await;
    }

    #[tokio::test]
    async fn the_next_request_is_answered_after_the_work_that_follows_the_last_answer() {
        let mut asked = Asked::new().await;
        asked.read_answer().await;
        asked.started.notified().await;
        asked.ask().await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        let mut byte = [0];
        assert!(asked.client.read(&mut byte).now_or_never().is_none());
        asked.finish.notify_one();
        asked.read_answer().await;
    }

    #[tokio::test]
    async fn work_whose_answer_is_dropped_unsent_still_runs() {
        let started = Arc::new(Notify::new());
        let starts = started.clone();
        let work = async move { starts.notify_one() };
        drop(runs_after(
            &Lifetime::new(),
            answer(StatusCode::OK, ""),
            Box::pin(work),
        ));
        started.notified().await;
    }
}
