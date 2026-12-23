use std::sync::Arc;
use std::time::Duration;

use attn_rt::files;
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::json;
use tokio::net::{TcpListener, TcpStream};

use super::Daemon;
use super::websocket::{ACCEPT_RETRY, answer, listener};
use crate::config;

const INDEX: &str = "attn diagnostics\n\n/debug/vars    process + session snapshot (JSON)\n";

/// Serves what the process holds, when `ATTN_PPROF` asks for it. A daemon that cannot serve it runs without.
pub async fn listen(d: &Arc<Daemon>) {
    let Some(address) = config::diagnostics_address() else {
        return;
    };
    match listener(&address, "ATTN_HARNESS_DIAG_LISTENER_FD").await {
        Ok(listener) => {
            d.logf(&format!(
                "diagnostics endpoint listening on http://{address}/ (/debug/vars)"
            ));
            let serving = d.clone();
            d.life.go("serveDiagnostics", async move {
                serving.serve_diagnostics(listener).await
            });
        }
        Err(err) => d.logf(&format!(
            "diagnostics endpoint failed to start on {address}: {err}"
        )),
    }
}

fn cpu_time_ms() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return 0;
    }
    let spent = |time: libc::timeval| Duration::new(time.tv_sec as u64, time.tv_usec as u32 * 1000);
    (spent(usage.ru_utime) + spent(usage.ru_stime)).as_millis() as u64
}

/// None where the system has no /proc.
fn resident_bytes(fs: &files::Fs) -> Option<i64> {
    let pages = fs.read_to_string("/proc/self/statm").ok()?;
    let resident: i64 = pages.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
}

impl Daemon {
    async fn serve_diagnostics(self: Arc<Self>, listener: TcpListener) {
        loop {
            let accepted = tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, _)) => {
                    let d = self.clone();
                    self.life.go("serveDiagnosticsConnection", async move {
                        d.serve_diagnostics_connection(conn).await
                    });
                }
                Err(err) => {
                    self.logf(&format!("diagnostics accept error: {err}"));
                    tokio::time::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    }

    async fn serve_diagnostics_connection(self: Arc<Self>, conn: TcpStream) {
        let service = hyper::service::service_fn(|request| {
            let d = self.clone();
            async move { Ok::<_, std::convert::Infallible>(d.answer_diagnostics(request).await) }
        });
        let serving = hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(conn), service);
        tokio::select! {
            biased;
            () = self.life.done().cancelled() => {}
            _ = serving => {}
        }
    }

    async fn answer_diagnostics(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        match request.uri().path() {
            "/" => answer(StatusCode::OK, INDEX),
            "/debug/vars" => {
                let vars = self.process_vars().await;
                let mut response = answer(StatusCode::OK, format!("{vars:#}\n"));
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                response
            }
            _ => answer(StatusCode::NOT_FOUND, "404 page not found\n"),
        }
    }

    async fn process_vars(&self) -> serde_json::Value {
        let (open_fds, resident_bytes) = files::run(|fs| {
            let open = fs
                .list("/dev/fd")
                .map_or(0, |open| open.len().saturating_sub(1));
            (open, resident_bytes(fs))
        })
        .await;
        let runtime = tokio::runtime::Handle::current().metrics();
        json!({
            "pid": std::process::id(),
            "ws_addr": format!("{}:{}", config::ws_bind_address(), config::ws_port()),
            "tasks": runtime.num_alive_tasks(),
            "workers": runtime.num_workers(),
            "resident_bytes": resident_bytes,
            "cpu_time_ms": cpu_time_ms(),
            "open_fds": open_fds,
            "sessions": self.backend.terminal_ids().len(),
            "pty_backend": "shared",
            "doc_subscriptions": self.documents.live_queries(),
        })
    }
}
