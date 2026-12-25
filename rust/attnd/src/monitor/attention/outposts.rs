//! Where the supervisor starts: with the home, and with each link to a machine whose sessions it looks after.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_harness::Error;
use attn_protocol::Session;
use attn_rt::CancelCtx;
use attn_rt::bus::EventLog;
use attn_store::trim_garden_receipts;

use crate::daemon::Daemon;
use crate::machines::bridge_session::BridgeSession;

/// The links that were looked at, each once, and the machines whose sessions were taken up since the home started.
#[derive(Default)]
pub(super) struct Outposts {
    started: HashSet<String>,
    checking: HashMap<String, Arc<BridgeSession>>,
}

impl Outposts {
    /// Whether the machine's sessions are taken up for the first time, or None when this link was looked at.
    fn begin(&mut self, host: &str, link: &Arc<BridgeSession>) -> Option<bool> {
        let known = self.checking.get(host);
        if known.is_some_and(|known| Arc::ptr_eq(known, link)) {
            return None;
        }
        self.checking.insert(host.into(), link.clone());
        Some(!self.started.contains(host))
    }

    fn note_started(&mut self, host: &str, link: &Arc<BridgeSession>) {
        let known = self.checking.get(host);
        if known.is_some_and(|known| Arc::ptr_eq(known, link)) {
            self.started.insert(host.into());
        }
    }
}

fn host_of(session: &Session) -> &str {
    session.host.as_deref().unwrap_or_default()
}

impl Daemon {
    pub(super) async fn attention_host_ready(&self, record: &Session) -> bool {
        match host_of(record) {
            "" => true,
            host => {
                let link = self.outpost_session_for(host).await;
                link.is_ok_and(|link| link.recovered())
            }
        }
    }

    pub(super) fn host_unavailable(&self, host: &str, err: &Error) -> bool {
        !host.is_empty() && (self.outpost_unreachable(err) || !self.bridge_answered(err))
    }

    pub(crate) async fn start_attention_checkpoints(self: &Arc<Self>, home: CancelCtx) {
        if home.err().is_some() {
            return;
        }
        self.monitors.attention.kept.lock().started_at = Some(self.clock.wall());
        if !self.load_attention_log(&home).await {
            return;
        }
        {
            let mut kept = self.monitors.attention.kept.lock();
            if home.err().is_some() {
                return;
            }
            kept.loaded = true;
        }
        let d = self.clone();
        self.spawn_held("attentionDaemonStart", move |ctx| async move {
            d.take_up_attention(&home, &ctx).await;
        });
    }

    async fn take_up_attention(self: &Arc<Self>, home: &CancelCtx, ctx: &CancelCtx) {
        let over = || home.err().is_some() || ctx.err().is_some();
        if over() {
            return;
        }
        let now = self.clock.wall();
        for session in self.store.sessions("").await {
            if over() {
                return;
            }
            if host_of(&session).is_empty() {
                self.resume_attention(&session, now).await;
            }
        }
        let outposts = match self.store.list_outposts().await {
            Ok(outposts) => outposts,
            Err(err) => {
                self.logf(&format!("attention: list outposts at start: {err}"));
                return;
            }
        };
        for outpost in outposts {
            if over() {
                return;
            }
            if let Ok(link) = self.outpost_session_for(&outpost.id).await
                && link.recovered()
            {
                self.check_outpost_attention(home, &outpost.id, &link).await;
            }
        }
    }

    pub(crate) async fn check_outpost_attention(
        self: &Arc<Self>,
        home: &CancelCtx,
        host: &str,
        link: &Arc<BridgeSession>,
    ) {
        let over = || home.err().is_some() || !link.active();
        if over() || host.is_empty() || !link.recovered() {
            return;
        }
        let first = {
            let mut kept = self.monitors.attention.kept.lock();
            let loaded = kept.loaded;
            loaded.then(|| kept.outposts.begin(host, link)).flatten()
        };
        let Some(first) = first else {
            return;
        };
        let now = self.clock.wall();
        for record in self.store.sessions("").await {
            if over() {
                return;
            }
            if host_of(&record) != host {
                continue;
            }
            if first {
                self.resume_attention(&record, now).await;
            } else if self.attention_watches(Some(&record)).await {
                let view = self.runtime_view(&record.id).await;
                self.resume_wait(&record.id, &view).await;
                self.resume_dispatcher_notice(&record.id);
                self.resume_finished(&record.id, &view).await;
            }
        }
        if first {
            if over() {
                return;
            }
            let mut kept = self.monitors.attention.kept.lock();
            kept.outposts.note_started(host, link);
        }
        for (session, checkpoint) in self.take_deferred(host).await {
            if over() {
                self.defer_attention(&session, checkpoint).await;
                continue;
            }
            self.attention_checkpoint(&session, checkpoint).await;
        }
    }

    pub(crate) async fn read_last_fact(self: &Arc<Self>) {
        let log = EventLog::new(self.store.database(), Box::new(trim_garden_receipts));
        let last = log.newest_at().await.unwrap_or_default();
        self.monitors.attention.kept.lock().last_fact_at = last;
    }
}
