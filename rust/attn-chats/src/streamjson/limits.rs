use attn_claude_sdk::claudesdk::{Assistant, Message};
use attn_harness::chatlog::{End, FailureKind};
use attn_protocol::ChatWeeklyLimit;
use attn_rt::gojson::{from_json, is_default};
use serde::{Deserialize, Serialize};

use super::effects::{Fx, read};

const REJECTED: &str = "rejected";
const RATE_LIMIT_REPLY_ERROR: &str = "rate_limit";

fn allows(status: &str) -> bool {
    matches!(status, "allowed" | "allowed_warning")
}

/// A failure names a limit by its period only.
fn name_of(limit: &str) -> &'static str {
    match limit {
        "five_hour" => "Five-hour limit",
        "seven_day" | "seven_day_overage_included" | "seven_day_opus" | "seven_day_sonnet" => {
            "Weekly limit"
        }
        _ => "",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Limit {
    #[serde(rename = "type", skip_serializing_if = "is_default")]
    kind: String,
    #[serde(skip_serializing_if = "is_default")]
    resets_at: i64,
}

from_json! {
    struct LimitInfo {
        status: String,
        #[serde(rename = "resetsAt")]
        resets_at: Option<f64>,
        #[serde(rename = "rateLimitType")]
        kind: String,
        #[serde(rename = "overageStatus")]
        overage_status: String,
        #[serde(rename = "isUsingOverage")]
        is_using_overage: bool,
        #[serde(rename = "overageInUse")]
        overage_in_use: bool,
        #[serde(rename = "unifiedWindows")]
        windows: Windows,
    }

    struct Windows {
        seven_day: Option<Window>,
    }

    struct Window {
        utilization: Option<f64>,
        #[serde(rename = "resetsAt")]
        resets_at: Option<f64>,
    }

    struct LimitEvent {
        rate_limit_info: LimitInfo,
    }

    struct LimitedReply {
        api_error_params: ReplyParams,
    }

    struct ReplyParams {
        rate_limit_info: Option<LimitInfo>,
    }
}

impl Window {
    fn used(&self) -> Option<ChatWeeklyLimit> {
        Some(ChatWeeklyLimit {
            percent: (self.utilization? * 100.0).round() as i64,
            resetsAt: (self.resets_at? * 1000.0) as i64,
        })
    }
}

impl Fx<'_> {
    pub(super) async fn rate_limit(&mut self, message: &Message) -> bool {
        if message.kind() != "rate_limit_event" {
            return false;
        }
        if let Some(event) = read::<LimitEvent>(message.raw.get()) {
            self.weekly(&event.rate_limit_info.windows).await;
            self.limited(event.rate_limit_info);
        }
        true
    }

    async fn weekly(&self, windows: &Windows) {
        let Some(week) = windows.seven_day.as_ref().and_then(Window::used) else {
            return;
        };
        let harness = self.m.chat.harness();
        let limits = harness.weekly_limits();
        limits
            .heard(harness.host(), harness.id(), Some(week), self.at())
            .await;
    }

    pub(super) fn limited_reply(&mut self, reply: &Assistant) {
        if reply.error == RATE_LIMIT_REPLY_ERROR
            && let Some(raw) = &reply.raw
            && let Some(read) = read::<LimitedReply>(raw.get())
            && let Some(info) = read.api_error_params.rate_limit_info
        {
            self.limited(info);
        }
    }

    /// Holds the limit that a rejected status names until the run ends, unless overage lets the run go on, and lets it go
    /// at an allowed status for the same limit.
    fn limited(&mut self, info: LimitInfo) {
        let goes_on = allows(&info.overage_status) || info.is_using_overage || info.overage_in_use;
        if info.status == REJECTED && !goes_on {
            self.s.limit = Some(Limit {
                kind: info.kind,
                resets_at: info.resets_at.unwrap_or_default() as i64,
            });
            self.dirty = true;
        } else if allows(&info.status)
            && self
                .s
                .limit
                .as_ref()
                .is_some_and(|held| held.kind == info.kind)
        {
            self.s.limit = None;
            self.dirty = true;
        }
    }
}

/// Says on a failed end that the limit held in the run is why.
pub(super) fn give_reason(held: Option<Limit>, end: &mut End) {
    if let (Some(held), Some(failure)) = (held, &mut end.failure) {
        failure.kind = FailureKind::RateLimited;
        failure.limit = name_of(&held.kind).into();
        failure.resets_at = held.resets_at;
    }
}
