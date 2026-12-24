use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_protocol::SessionID;
use serde::{Deserialize, Serialize};

use super::{Checkpoint, Failure, Kind, Label};
use crate::RawJson;
use crate::names::{known, names, or_empty};

pub const DECISION_LOG_FILE: &str = "attention-decisions.jsonl";

names! {
    pub enum LogKind {
        Verdict = "verdict",
        Surfaced = "surfaced",
        FollowUp = "follow_up",
        Notice = "notice",
        WaitEnded = "wait_ended",
        NoticeDeadline = "notice_deadline",
        Marked = "marked",
        Unmarked = "unmarked",
        FinishedEnded = "finished_ended",
    }
}

/// One line of the decision log. A name that this attn does not know is read as none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogEntry {
    #[serde(serialize_with = "or_empty", deserialize_with = "known")]
    pub kind: Option<LogKind>,
    #[serde(with = "time")]
    pub at: Option<SystemTime>,
    pub session: SessionID,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub to: SessionID,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub checkpoint: Option<Checkpoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subjects: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(with = "time", skip_serializing_if = "Option::is_none")]
    pub stop: Option<SystemTime>,
    #[serde(with = "time", skip_serializing_if = "Option::is_none")]
    pub wait_since: Option<SystemTime>,
    #[serde(with = "time", skip_serializing_if = "Option::is_none")]
    pub silent_since: Option<SystemTime>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub verdict: Option<Kind>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub decider: String,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub label: Option<Label>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub failure: Option<Failure>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "known")]
    pub fallback: Option<Failure>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fallback_reason: String,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        serialize_with = "write_probabilities"
    )]
    pub probabilities: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub latency_ms: i64,
    #[serde(with = "time", skip_serializing_if = "Option::is_none")]
    pub verdict_at: Option<SystemTime>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub follow_up: String,
    #[serde(skip_serializing_if = "RawJson::is_empty")]
    pub facts: RawJson,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

pub(super) fn write_probabilities<S: serde::Serializer>(
    probabilities: &BTreeMap<String, f64>,
    to: S,
) -> Result<S::Ok, S::Error> {
    struct Float(f64);

    impl Serialize for Float {
        fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
            attn_transcript::gojson::write_float(&self.0, to)
        }
    }

    to.collect_map(probabilities.iter().map(|(name, p)| (name, Float(*p))))
}

mod time {
    use std::time::SystemTime;

    use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(at: &Option<SystemTime>, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&rfc3339_nano(at.unwrap_or_else(zero_time)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<SystemTime>, D::Error> {
        let Some(text) = Option::<String>::deserialize(from)? else {
            return Ok(None);
        };
        let at = parse_rfc3339(&text)
            .ok_or_else(|| D::Error::custom(format!("{text:?} is not a time")))?;
        Ok(Some(at).filter(|at| *at != zero_time()))
    }
}
