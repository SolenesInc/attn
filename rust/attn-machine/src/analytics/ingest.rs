use std::time::Duration;

use attn_rt::golang;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const UNKNOWN_INSTALL: &str = "attn-ingest does not know this install's token";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registration {
    pub install_id: String,
    pub token: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Accepted {
    pub accepted: i64,
    pub duplicates: i64,
}

/// A limit that a batch went over.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Refusal {
    pub limit: String,
    pub value: i64,
    pub observed: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub retry_after_s: i64,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference to the field"
)]
fn is_zero(seconds: &i64) -> bool {
    *seconds == 0
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusalError {
    pub status: u16,
    pub refusal: Refusal,
    pub body: String,
}

impl RefusalError {
    /// Reads whatever the answer has of a refusal. An answer that is not JSON is the reason as it stands.
    pub fn of(status: u16, body: &[u8]) -> RefusalError {
        let text = golang::tolerant_text(body);
        let answer: Value = serde_json::from_str(&text).unwrap_or_default();
        let number = |name: &str| answer[name].as_i64().unwrap_or_default();
        let words = |name: &str| answer[name].as_str().unwrap_or_default();
        RefusalError {
            status,
            refusal: Refusal {
                limit: words("limit").into(),
                value: number("value"),
                observed: number("observed"),
                retry_after_s: number("retry_after_s"),
            },
            body: match words("error") {
                "" => text.trim().into(),
                error => error.into(),
            },
        }
    }
}

impl std::fmt::Display for RefusalError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let refusal = &self.refusal;
        if refusal.limit.is_empty() {
            let (status, body) = (self.status, &self.body);
            return write!(to, "attn-ingest refused the batch with {status}: {body}");
        }
        write!(
            to,
            "attn-ingest refused the batch: {} is {}, and this batch would make it {}",
            refusal.limit, refusal.value, refusal.observed
        )?;
        match u64::try_from(refusal.retry_after_s) {
            Ok(seconds @ 1..) => {
                let wait = golang::duration_string(Duration::from_secs(seconds));
                write!(to, "; retrying in {wait}")
            }
            _ => Ok(()),
        }
    }
}

impl std::error::Error for RefusalError {}
