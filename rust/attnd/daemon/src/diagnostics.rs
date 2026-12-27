use std::sync::Arc;

use attn_foundation::config;
use attn_machine::diag;
use attn_machine::diag::Stats;
use attn_rt::BoxFuture;

use crate::prelude::*;
use crate::websocket::listener;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Serves what the process holds, when `ATTN_PPROF` asks for it. A daemon that cannot serve it runs without.
pub async fn listen(d: &Arc<Daemon>) {
    let Some(address) = config::pprof_addr() else {
        return;
    };
    match listener(&address, &d.harness_listeners.diagnostics).await {
        Ok(listener) => {
            d.logf(&format!(
                "diagnostics endpoint listening on http://{address}/ (/debug/vars)"
            ));
            let (asked, logging) = (Arc::downgrade(d), Arc::downgrade(d));
            let stats = move || -> BoxFuture<Stats> {
                let stats = asked.upgrade().map(|d| d.diag_stats()).unwrap_or_default();
                Box::pin(std::future::ready(stats))
            };
            let logf = move |line: String| {
                if let Some(d) = logging.upgrade() {
                    d.logf(&line);
                }
            };
            diag::serve(&d.life, listener, Arc::new(stats), Arc::new(logf));
        }
        Err(err) => d.logf(&format!(
            "diagnostics endpoint failed to start on {address}: {err}"
        )),
    }
}

#[methods]
impl Daemon {
    fn diag_stats(&self) -> Stats {
        Stats {
            ws_addr: format!("{}:{}", config::ws_bind_address(), self.ws_port),
            sessions: self.backend.terminal_ids().len(),
            pty_backend: "shared".into(),
            worker_pids: Some(self.backend.worker_pids()),
            doc_subscriptions: self.documents.live_queries(),
            live_docs: self.open_documents.live_count(),
        }
    }
}
