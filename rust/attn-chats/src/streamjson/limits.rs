use attn_claude_sdk::claudesdk::{Assistant, Message};
use attn_harness::chatlog::{End, Outcome, REASON_RATE_LIMITED, RateLimit};
use attn_rt::gojson::{from_json, is_default};
use serde::{Deserialize, Serialize};

use super::effects::{Fx, read};

const REJECTED: &str = "rejected";
const RATE_LIMIT_REPLY_ERROR: &str = "rate_limit";

fn allows(status: &str) -> bool {
    matches!(status, "allowed" | "allowed_warning")
}

fn name_of(limit: &str) -> &'static str {
    match limit {
        "five_hour" => "Five-hour limit",
        "seven_day" | "seven_day_overage_included" => "Weekly limit",
        "seven_day_opus" => "Weekly Opus limit",
        "seven_day_sonnet" => "Weekly Sonnet limit",
        "overage" => "Extra usage limit",
        _ => "Usage limit",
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

impl Fx<'_> {
    pub(super) fn rate_limit(&mut self, message: &Message) -> bool {
        if message.kind() != "rate_limit_event" {
            return false;
        }
        if let Some(event) = read::<LimitEvent>(message.raw.get()) {
            self.limited(event.rate_limit_info);
        }
        true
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
    let Some(held) = held.filter(|_| end.outcome == Outcome::FAILED) else {
        return;
    };
    end.reason = REASON_RATE_LIMITED.into();
    end.rate_limit = Some(RateLimit {
        name: name_of(&held.kind).into(),
        resets_at: held.resets_at,
    });
}
