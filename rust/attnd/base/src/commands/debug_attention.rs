use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_rt::{gojson, golang};
use serde::de::Error;
use serde::{Deserialize, Deserializer};

gojson::from_json! {
    /// A line of the decision log with its names as they are written, also those that this attn does not know. Every field
    /// is here because Go passes over a line in which any of them is of another type.
    pub struct Entry {
        pub kind: String,
        pub at: Option<SystemTime> as "time",
        pub session: String,
        pub to: String,
        pub checkpoint: String,
        #[allow(dead_code)] pub subjects: Vec<Option<String>>,
        #[allow(dead_code)] pub key: String,
        #[allow(dead_code)] pub stop: Option<SystemTime> as "time",
        #[allow(dead_code)] pub wait_since: Option<SystemTime> as "time",
        #[allow(dead_code)] pub silent_since: Option<SystemTime> as "time",
        pub verdict: String,
        pub decider: String,
        pub label: String,
        pub reason: String,
        #[allow(dead_code)] pub failure: String,
        pub fallback: String,
        pub fallback_reason: String,
        #[allow(dead_code)] pub probabilities: BTreeMap<String, Option<f64>>,
        pub latency_ms: i64,
        pub verdict_at: Option<SystemTime> as "time",
        pub follow_up: String,
    }
}

fn time<'de, D: Deserializer<'de>>(from: D) -> Result<Option<SystemTime>, D::Error> {
    let Some(text) = Option::<String>::deserialize(from)? else {
        return Ok(None);
    };
    golang::timeparse::rfc3339(text.as_bytes())
        .map(Some)
        .map_err(D::Error::custom)
}

impl Entry {
    pub fn at(&self) -> SystemTime {
        self.at.unwrap_or_else(golang::zero_time)
    }

    pub fn describe(&self) -> String {
        let Entry {
            session,
            to,
            checkpoint,
            decider,
            reason,
            ..
        } = self;
        let line = format!("{} {session}", golang::log_time(self.at()));
        let verdict = match self.label.as_str() {
            "" => self.verdict.clone(),
            label => format!("{} ({label})", self.verdict),
        };
        match self.kind.as_str() {
            "surfaced" => return format!("{line} surfaced {verdict} by {decider}: {reason}"),
            "marked" => return format!("{line} marked finished by {decider}: {reason}"),
            "unmarked" => return format!("{line} finished mark cleared"),
            "finished_ended" => return format!("{line} finished check ended"),
            "notice" if checkpoint.is_empty() => return format!("{line} notice to {to}"),
            "notice" => return format!("{line} {checkpoint} notice to {to}"),
            "wait_ended" => return format!("{line} supervised wait ended"),
            "notice_deadline" => {
                return format!("{line} answer window of the notice to {to} ran out");
            }
            "follow_up" => {
                let of = self.verdict_at.map(golang::log_time).unwrap_or_default();
                return format!("{line} follow-up {} (verdict at {of})", self.follow_up);
            }
            _ => {}
        }
        let mut line = match checkpoint.as_str() {
            "" => format!("{line} {verdict} by {decider}: {reason}"),
            checkpoint => format!("{line} {checkpoint} {verdict} by {decider}: {reason}"),
        };
        if self.latency_ms > 0 {
            line += &format!(" ({} ms)", self.latency_ms);
        }
        if !self.fallback.is_empty() {
            line += &format!(" fallback {}: {}", self.fallback, self.fallback_reason);
        }
        line
    }
}
