//! Where the supervisor starts: with the home, and with each link to a machine whose sessions it looks after.

use std::sync::Arc;

use attn_harness::Error;
use attn_protocol::Session;
use attn_rt::CancelCtx;
use attn_rt::bus::EventLog;
use attn_store::trim_garden_receipts;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::monitor::attention::outposts::Outposts;

#[methods]
impl Outposts {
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

#[methods]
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
        for session in self
            .store
            .across_profiles("attention startup resumes monitoring across all open sessions")
            .sessions("")
            .await
        {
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
        for record in self
            .store
            .across_profiles("outpost attention resumes monitoring for sessions on that host")
            .sessions("")
            .await
        {
            if over() {
                return;
            }
            if host_of(&record) != host {
                continue;
            }
            if first {
                self.resume_attention(&record, now).await;
            } else if self.attention_watches(Some(&record)).await {
                let view = self.runtime_view(record.id.as_str()).await;
                self.resume_wait(record.id.as_str(), &view).await;
                self.resume_dispatcher_notice(record.id.as_str());
                self.resume_finished(record.id.as_str(), &view).await;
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
                self.defer_attention(session.as_str(), checkpoint).await;
                continue;
            }
            self.attention_checkpoint(session.as_str(), checkpoint)
                .await;
        }
    }

    pub(crate) async fn read_last_fact(self: &Arc<Self>) {
        let log = EventLog::new(self.store.database(), Box::new(trim_garden_receipts));
        let last = log.newest_at().await.unwrap_or_default();
        self.monitors.attention.kept.lock().last_fact_at = last;
    }
}
