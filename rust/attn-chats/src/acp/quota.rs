//! How much of the account's plan is used, which an agent with ACP's quota capability answers and sends again once it
//! changed.

use attn_harness::Error;
use attn_network::acp::{Empty, METHOD_QUOTA_STATUS, QuotaMeter, QuotaStatus};
use attn_protocol::ChatLimit;
use attn_rt::golang;

use super::handler::Fx;
use crate::chat::{FIVE_HOURS, MONTH, WEEK, millis_of};

fn limit(meter: &QuotaMeter) -> Option<ChatLimit> {
    let period = match &meter.window[..] {
        "PT5H" => FIVE_HOURS,
        "P7D" => WEEK,
        "P30D" => MONTH,
        _ => return None,
    };
    let reset = golang::parse_rfc3339(&meter.resets_at)?;
    Some(period.limit(meter.used_percent?.round() as i64, millis_of(reset) / 1000))
}

impl Fx<'_> {
    pub(super) fn ask_quota(&mut self) -> Result<(), Error> {
        let harness = self.h.chat.harness();
        let has_plan = harness.def().plan_pool.is_some();
        if !has_plan || !harness.plan_limits().due(harness.id(), self.st.now()) {
            return Ok(());
        }
        self.call(METHOD_QUOTA_STATUS, &Empty {}, "")
    }

    /// Pools without the plan's own say nothing of the plan: codex-acp 2.17.0 sends only the pool that a turn used until
    /// someone asked it for all of them.
    pub(super) async fn heard_quota(&mut self, status: &QuotaStatus, at: i64) {
        let harness = self.h.chat.harness();
        let Some(plan) = harness.def().plan_pool else {
            return;
        };
        let pool = status.pools.iter().find(|pool| pool.pool_id == plan);
        if pool.is_none() && !status.pools.is_empty() {
            return;
        }
        let meters = pool.map_or(&[][..], |pool| &pool.meters);
        let limits = meters.iter().filter_map(limit);
        harness
            .plan_limits()
            .heard(harness.host(), harness.id(), limits.collect(), at)
            .await;
    }
}
