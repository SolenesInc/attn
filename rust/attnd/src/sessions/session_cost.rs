//! What a session has used, and what that cost.

use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::{Session, SessionLedgerEntry, SessionUsage, SessionUsageModel};
use attn_rt::bus::Event;
use attn_session_monitor::{COST_FACT_TIMER, COST_FACT_WINDOW};
use attn_transcript::sessioncost::{Settings, Totals, summarize};
use parking_lot::Mutex;

use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_COST_CHANGED;

/// The sessions whose cost was told within the window, and whether it grew since.
#[derive(Default)]
pub struct CostWindows {
    grew: Mutex<HashMap<String, bool>>,
}

impl Daemon {
    pub async fn publish_session_cost_changed(self: &Arc<Self>, session: &str) {
        {
            let mut windows = self.sessions.cost_windows.grew.lock();
            if let Some(grew) = windows.get_mut(session) {
                *grew = true;
                return;
            }
            windows.insert(session.into(), false);
        }
        self.publish_cost_and_open_window(session).await;
    }

    async fn publish_cost_and_open_window(self: &Arc<Self>, session: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "it is told at most once in a window, whatever was written in it"
        )]
        self.publish_fact(SESSION_COST_CHANGED, session).await;
        self.open_cost_window(session);
    }

    fn open_cost_window(self: &Arc<Self>, session: &str) {
        let (d, session) = (Arc::downgrade(self), session.to_string());
        let end = move || -> attn_rt::BoxFuture<()> {
            Box::pin(async move {
                if let Some(d) = d.upgrade() {
                    d.end_session_cost_window(&session).await;
                }
            })
        };
        let window = self
            .life
            .after_func(&self.clock, COST_FACT_TIMER, COST_FACT_WINDOW, end);
        window.detach();
    }

    async fn end_session_cost_window(self: &Arc<Self>, session: &str) {
        {
            let mut windows = self.sessions.cost_windows.grew.lock();
            match windows.get_mut(session) {
                Some(grew) if *grew => *grew = false,
                _ => {
                    windows.remove(session);
                    return;
                }
            }
        }
        self.publish_cost_and_open_window(session).await;
    }

    pub async fn decorate_session_with_cost(&self, session: &mut Session) {
        let Ok(cost) = self.store.session_cost(&session.id).await else {
            return;
        };
        if let Some(usage) = session_usage(&cost, &self.setting_values()) {
            session.usage = Some(usage);
        }
    }

    pub async fn decorate_ledger_entries_with_usage(&self, entries: &mut [SessionLedgerEntry]) {
        let ids = entries.iter().map(|entry| entry.id.clone()).collect();
        let costs = match self.store.session_cost_usages(ids).await {
            Ok(costs) => costs,
            Err(err) => return self.logf(&format!("session ledger: read usage: {err}")),
        };
        let settings = self.setting_values();
        for entry in entries {
            let cost = costs.get(&entry.id);
            entry.usage = cost.and_then(|cost| session_usage(cost, &settings));
        }
    }

    pub async fn decorate_ledger_entry_with_usage(&self, entry: &mut SessionLedgerEntry) {
        let costs = self.store.session_cost_usages(vec![entry.id.clone()]).await;
        let costs = match costs {
            Ok(costs) => costs,
            Err(err) => {
                let id = &entry.id;
                return self.logf(&format!("session ledger: read usage for {id}: {err}"));
            }
        };
        let settings = self.setting_values();
        let cost = costs.get(&entry.id);
        entry.usage = cost.and_then(|cost| session_usage(cost, &settings));
    }

    /// Has every session's cost read again, after a price changed.
    pub async fn publish_session_cost_reprices(&self) {
        let mut facts = Vec::new();
        for session in self.store.sessions("").await {
            let Ok(cost) = self.store.session_cost(&session.id).await else {
                continue;
            };
            let used = summarize(&cost.ledger, &Settings::new()).has_usage;
            if used || cost.usage_unavailable {
                facts.push(Event::new(SESSION_COST_CHANGED, &session.id));
            }
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the prices changed, not the store"
        )]
        self.publish_facts(facts).await;
    }
}

fn session_usage(cost: &Totals, settings: &Settings) -> Option<SessionUsage> {
    if cost.usage_unavailable {
        return None;
    }
    let summary = summarize(&cost.ledger, settings);
    if !summary.has_usage || !summary.valid {
        return None;
    }
    let models = summary.models.into_iter().map(|row| SessionUsageModel {
        model: row.model,
        purpose: row.purpose,
        input_tokens: row.usage.input_tokens,
        output_tokens: row.usage.output_tokens,
        cache_read_tokens: row.usage.cache_read_input_tokens,
        cache_write_5m_tokens: row.usage.cache_write_5m_input_tokens,
        cache_write_1h_tokens: row.usage.cache_write_1h_input_tokens,
        cache_write_unclassified_tokens: row.usage.unclassified_cache_write_tokens,
        total_tokens: row.total_tokens,
        has_unpriced_usage: row.unpriced_reason.is_some(),
        cost_usd: row.cost_usd,
        unpriced_reason: row.unpriced_reason.map(str::to_string),
    });
    Some(SessionUsage {
        total_tokens: summary.total_tokens,
        has_unpriced_usage: summary.has_unpriced_usage,
        measurement_incomplete: cost.measurement_incomplete.then_some(true),
        cost_usd: summary.cost_usd,
        models: models.collect(),
    })
}
