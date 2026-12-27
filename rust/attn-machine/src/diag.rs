//! What the process holds and how long the machine has been up, and a server on this machine that shows it.

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "linux")]
mod linux;
mod process_memory;
mod sample;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use attn_rt::{BoxFuture, Lifetime};
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};

#[cfg(target_os = "macos")]
use darwin as system;
#[cfg(target_os = "linux")]
use linux as system;

pub use process_memory::*;
pub use sample::{ProcessSample, cpu_time, sample};
pub use system::boot_time;

const INDEX: &str = "attn diagnostics\n\n/debug/vars    process + session/worker snapshot (JSON)\n";

const NO_PROFILES: &str = "this daemon is a Rust process, which has no Go profiles; read /debug/vars, or profile it with perf or Instruments\n";

// Not measured: a pause so that a daemon out of file descriptors does not spin.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// What the daemon adds to what its process shows.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub ws_addr: String,
    pub sessions: usize,
    pub pty_backend: String,
    pub worker_pids: Option<BTreeMap<String, i32>>,
    pub doc_subscriptions: usize,
    pub live_docs: usize,
}

pub type StatsFunc = Arc<dyn Fn() -> BoxFuture<Stats> + Send + Sync>;

type Log = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone)]
struct Server {
    life: Lifetime,
    stats: StatsFunc,
    logf: Log,
}

/// Serves until the lifetime ends.
pub fn serve(life: &Lifetime, listener: TcpListener, stats: StatsFunc, logf: Log) {
    let server = Server {
        life: life.clone(),
        stats,
        logf,
    };
    life.go("serveDiagnostics", server.accept(listener));
}

impl Server {
    #[expect(
        clippy::disallowed_methods,
        reason = "it paces retries of a socket that refuses to accept"
    )]
    async fn accept(self, listener: TcpListener) {
        loop {
            let accepted = tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, _)) => {
                    let connection = self.clone().serve(conn);
                    self.life.go("serveDiagnosticsConnection", connection);
                }
                Err(err) => {
                    (self.logf)(format!("diagnostics accept error: {err}"));
                    tokio::time::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    }

    async fn serve(self, conn: TcpStream) {
        let service = hyper::service::service_fn(|request| {
            let server = self.clone();
            async move { Ok::<_, std::convert::Infallible>(server.answer(request).await) }
        });
        let serving = hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(conn), service);
        tokio::select! {
            biased;
            () = self.life.done().cancelled() => {}
            _ = serving => {}
        }
    }

    async fn answer(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let text = "text/plain; charset=utf-8";
        match request.uri().path() {
            "/" => response(StatusCode::OK, text, INDEX),
            "/debug/vars" => {
                let vars = format!("{:#}\n", vars((self.stats)().await, sample().await));
                response(StatusCode::OK, "application/json", vars)
            }
            path if path.starts_with("/debug/pprof/") => {
                response(StatusCode::NOT_IMPLEMENTED, text, NO_PROFILES)
            }
            _ => response(StatusCode::NOT_FOUND, text, "404 page not found\n"),
        }
    }
}

fn response(
    status: StatusCode,
    kind: &'static str,
    body: impl Into<Bytes>,
) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    let kind = HeaderValue::from_static(kind);
    response.headers_mut().insert(CONTENT_TYPE, kind);
    response
}

fn vars(stats: Stats, process: ProcessSample) -> Value {
    json!({
        "pid": std::process::id(),
        "ws_addr": stats.ws_addr,
        "tasks": process.tasks,
        "workers": process.workers,
        "resident_bytes": process.resident_bytes,
        "c_heap_in_use_bytes": process.c_heap_in_use_bytes,
        "c_heap_free_bytes": process.c_heap_free_bytes,
        "cpu_time_ms": process.cpu_time_ms,
        "open_fds": process.open_fds,
        "num_cpu": std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
        "sessions": stats.sessions,
        "pty_backend": stats.pty_backend,
        "worker_pids": stats.worker_pids,
        "doc_subscriptions": stats.doc_subscriptions,
        "live_docs": stats.live_docs,
    })
}
