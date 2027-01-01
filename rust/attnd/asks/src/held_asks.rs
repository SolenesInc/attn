//! Which session the user finds each open ask at, for the queue.

use std::sync::Arc;

use attn_foundation::setting::QUEUE_V2_ENABLED;
use attn_protocol::SessionID;
use attn_rt::golang::parse_rfc3339;

use crate::prelude::*;
use attnd_base::daemon::facts::{
    ASK_CLOSED, ASK_OPENED, ASK_PASSED, CREW_BOUND, CREW_RELEASED, CREW_UPDATED,
};
use attnd_base::sessions::projections::SESSIONS_UPDATED;
use attnd_macros::methods;
use attnd_state::asks::{HeldAsk, HeldAsks};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.projections.on(
        [
            ASK_OPENED,
            ASK_PASSED,
            ASK_CLOSED,
            CREW_BOUND,
            CREW_RELEASED,
            CREW_UPDATED,
        ],
        |d, _| async move { d.project_held_asks().await },
    );
    f.projections
        .on(crate::projections::MAY_STRAND, |d, event| async move {
            if d.on(&QUEUE_V2_ENABLED) && d.may_strand_shown_asks(&event).await {
                d.project_held_asks().await;
            }
        });
    f.setting_changed([&QUEUE_V2_ENABLED], |d, _| async move {
        *d.asks.held.lock().await = None;
        d.project_snapshot(SESSIONS_UPDATED).await;
    });
}

#[methods]
impl Daemon {
    pub async fn held_asks(&self) -> Arc<HeldAsks> {
        let mut held = self.asks.held.lock().await;
        if let Some(held) = &*held {
            return held.clone();
        }
        let read = Arc::new(self.read_held_asks().await);
        *held = Some(read.clone());
        read
    }

    async fn project_held_asks(&self) {
        if !self.on(&QUEUE_V2_ENABLED) {
            return;
        }
        let (before, now) = {
            let mut held = self.asks.held.lock().await;
            let now = Arc::new(self.read_held_asks().await);
            (held.replace(now.clone()).unwrap_or_default(), now)
        };
        let all = before
            .keys()
            .chain(now.keys().filter(|id| !before.contains_key(*id)));
        let changed: Vec<&SessionID> = all.filter(|id| before.get(*id) != now.get(*id)).collect();
        for session in changed {
            #[expect(
                clippy::disallowed_methods,
                reason = "it is a projection: the fact came first"
            )]
            self.broadcast_session("session_state_changed", session.as_str())
                .await;
        }
    }

    async fn read_held_asks(&self) -> HeldAsks {
        let open = self.store.open_asks().await.unwrap_or_else(|err| {
            self.logf(&format!("asks: reading the open asks for the queue: {err}"));
            Vec::new()
        });
        let mut held = HeldAsks::new();
        for asked in open.into_iter().filter(|asked| !asked.is_kept_from_user()) {
            let to = self.reply_address(&asked).await;
            let Some(holder) = self.inbox_holder(&to).await else {
                continue;
            };
            let since = match &asked.passed_at[..] {
                "" => &asked.created_at,
                passed_at => passed_at,
            };
            held.entry(holder.id).or_default().push(HeldAsk {
                since: parse_rfc3339(since),
                id: asked.id,
            });
        }
        for asks in held.values_mut() {
            asks.sort_by_key(|ask| ask.since);
        }
        held
    }
}
