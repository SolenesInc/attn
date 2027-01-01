//! Which session the user finds each open ask at, for the queue.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_foundation::setting::QUEUE_V2_ENABLED;
use attn_rt::golang::parse_rfc3339;

use crate::prelude::*;
use attnd_base::daemon::facts::{
    ASK_CLOSED, ASK_OPENED, ASK_PASSED, CREW_BOUND, CREW_RELEASED, CREW_UPDATED,
};
use attnd_base::sessions::projections::{QUEUE_ORDER_UPDATED, SESSIONS_UPDATED};
use attnd_macros::methods;
use attnd_state::asks::{HeldAsk, HeldAsks, HeldAsksRead, UnheldAsk};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const CHANGES_HOLDERS: [&str; 6] = [
    ASK_OPENED,
    ASK_PASSED,
    ASK_CLOSED,
    CREW_BOUND,
    CREW_RELEASED,
    CREW_UPDATED,
];

pub fn register(f: &mut Features) {
    f.reactions.on(CHANGES_HOLDERS, |d, _| async move {
        d.asks.held_changes.fetch_add(1, Ordering::SeqCst);
    });
    f.reactions
        .on(crate::projections::MAY_STRAND, |d, event| async move {
            if d.on(&QUEUE_V2_ENABLED) && d.may_strand_shown_asks(&event).await {
                d.asks.held_changes.fetch_add(1, Ordering::SeqCst);
            }
        });
    f.projections.on(CHANGES_HOLDERS, |d, _| async move {
        d.project_held_asks().await;
    });
    f.projections
        .on(crate::projections::MAY_STRAND, |d, event| async move {
            if d.on(&QUEUE_V2_ENABLED) && d.may_strand_shown_asks(&event).await {
                d.project_held_asks().await;
            }
        });
    f.setting_changed([&QUEUE_V2_ENABLED], |d, _| async move {
        d.asks.held_changes.fetch_add(1, Ordering::SeqCst);
        d.project_snapshot(SESSIONS_UPDATED).await;
    });
}

#[methods]
impl Daemon {
    pub async fn held_asks(&self) -> Arc<HeldAsks> {
        let mut held = self.asks.held.lock().await;
        self.freshen(&mut held).await;
        held.asks.clone()
    }

    pub async fn unheld_asks(&self) -> Arc<Vec<UnheldAsk>> {
        let mut held = self.asks.held.lock().await;
        self.freshen(&mut held).await;
        held.unheld.clone()
    }

    async fn freshen(&self, held: &mut HeldAsksRead) {
        let changes = self.asks.held_changes.load(Ordering::SeqCst);
        if held.changes == Some(changes) {
            return;
        }
        let (now, unheld) = self.read_held_asks().await;
        held.changes = Some(changes);
        held.unheld = Arc::new(unheld);
        let before = std::mem::replace(&mut held.asks, Arc::new(now));
        let now = &held.asks;
        let changed =
            (before.keys().chain(now.keys())).filter(|id| before.get(*id) != now.get(*id));
        held.unsent.extend(changed.cloned());
    }

    async fn project_held_asks(self: &Arc<Self>) {
        if !self.on(&QUEUE_V2_ENABLED) {
            return;
        }
        let changed = {
            let mut held = self.asks.held.lock().await;
            self.asks.held_changes.fetch_add(1, Ordering::SeqCst);
            self.freshen(&mut held).await;
            std::mem::take(&mut held.unsent)
        };
        for session in changed {
            #[expect(
                clippy::disallowed_methods,
                reason = "it is a projection: the fact came first"
            )]
            self.broadcast_session("session_state_changed", session.as_str())
                .await;
        }
        self.project_snapshot(QUEUE_ORDER_UPDATED).await;
    }

    async fn read_held_asks(&self) -> (HeldAsks, Vec<UnheldAsk>) {
        let open = self.store.open_asks().await.unwrap_or_else(|err| {
            self.logf(&format!("asks: reading the open asks for the queue: {err}"));
            Vec::new()
        });
        let mut held = HeldAsks::new();
        let mut unheld = Vec::new();
        for asked in open.into_iter().filter(|asked| !asked.is_kept_from_user()) {
            let to = self.reply_address(&asked).await;
            let since = match &asked.passed_at[..] {
                "" => &asked.created_at,
                passed_at => passed_at,
            };
            let ask = HeldAsk {
                since: parse_rfc3339(since),
                id: asked.id.clone(),
            };
            match self.inbox_holder(&to).await {
                Some(holder) => held.entry(holder.id).or_default().push(ask),
                None => match self.read_ask(asked).await {
                    Ok(shown) => unheld.push(UnheldAsk {
                        profile: shown.profile,
                        ask,
                    }),
                    Err(err) => self.logf(&format!("asks: an ask for the queue: {err}")),
                },
            }
        }
        for asks in held.values_mut() {
            asks.sort_by_key(|ask| ask.since);
        }
        (held, unheld)
    }
}
