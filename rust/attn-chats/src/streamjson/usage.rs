//! What Claude Code's /usage reads, which get_usage answers without a model. The SDK marks its shape as one that may change.

use attn_claude_sdk::claudesdk::{Error as SdkError, GetUsageRequest, Raw};
use attn_protocol::ChatLimit;
use attn_rt::gojson::from_json;
use attn_rt::golang;

use super::effects::{Fx, read};
use crate::chat::{FIVE_HOURS, Period, WEEK, millis_of};

pub(super) const USAGE_REF: &str = "usage";

from_json! {
    struct Usage {
        rate_limits_available: Option<bool>,
        rate_limits: Option<Windows>,
    }

    struct Windows {
        five_hour: Option<Window>,
        seven_day: Option<Window>,
    }

    struct Window {
        utilization: Option<f64>,
        resets_at: Option<String>,
    }
}

impl Window {
    fn limit(&self, period: &Period) -> Option<ChatLimit> {
        let reset = golang::parse_rfc3339(self.resets_at.as_ref()?)?;
        Some(period.limit(self.utilization?.round() as i64, millis_of(reset) / 1000))
    }
}

impl Fx<'_> {
    /// Asks how much of the plan is used, once the agent has nothing to do, goes on, and no chat asked lately.
    pub(super) async fn ask_usage(&mut self) {
        if !self.rests() || self.st.ends_rested() || self.s.asking_usage {
            return;
        }
        let harness = self.m.chat.harness();
        if !harness.plan_limits().due(harness.id(), self.st.now()) {
            return;
        }
        let request = GetUsageRequest {
            skip_behaviors: Some(true),
        };
        self.s.asking_usage = true;
        self.dirty = true;
        self.feed(self.call_core(USAGE_REF, request.into())).await;
    }

    pub(super) async fn used(&mut self, answer: Result<Option<Raw>, SdkError>) {
        self.s.asking_usage = false;
        self.dirty = true;
        let usage: Usage = answer
            .ok()
            .flatten()
            .and_then(|raw| read(raw.get()))
            .unwrap_or_default();
        let limits = match (usage.rate_limits_available, usage.rate_limits) {
            (Some(false), _) => Vec::new(),
            (_, Some(windows)) => [(windows.five_hour, FIVE_HOURS), (windows.seven_day, WEEK)]
                .into_iter()
                .filter_map(|(window, period)| window?.limit(&period))
                .collect(),
            _ => return,
        };
        let harness = self.m.chat.harness();
        harness
            .plan_limits()
            .heard(harness.host(), harness.id(), limits, self.at())
            .await;
    }
}
