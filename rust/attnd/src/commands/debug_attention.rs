use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_foundation::config;
use attn_harness::attention::DECISION_LOG_FILE;
use attn_rt::golang::filepath;
use attn_rt::{clock, gojson, golang};
use serde::{Deserialize, Deserializer, de::Error};

use super::debug::{JSON, TAIL, only_flags, text_flag};
use super::debug_read::{cutoff, print_lines, read_lines, tail_lines};

gojson::from_json! {
    /// A line of the decision log with its names as they are written, also those that this attn does not know. Every field
    /// is here because Go passes over a line in which any of them is of another type.
    struct Entry {
        kind: String,
        at: Option<SystemTime> as "time",
        session: String,
        to: String,
        checkpoint: String,
        #[allow(dead_code)] subjects: Vec<Option<String>>,
        #[allow(dead_code)] key: String,
        #[allow(dead_code)] stop: Option<SystemTime> as "time",
        #[allow(dead_code)] wait_since: Option<SystemTime> as "time",
        #[allow(dead_code)] silent_since: Option<SystemTime> as "time",
        verdict: String,
        decider: String,
        label: String,
        reason: String,
        #[allow(dead_code)] failure: String,
        fallback: String,
        fallback_reason: String,
        #[allow(dead_code)] probabilities: BTreeMap<String, Option<f64>>,
        latency_ms: i64,
        verdict_at: Option<SystemTime> as "time",
        follow_up: String,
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

pub fn run(args: &[String]) {
    let command = "debug attention";
    let flags = only_flags(
        command,
        &[TAIL, text_flag("since"), text_flag("session"), JSON],
        args,
    );
    let cutoff = cutoff(command, flags.string("since"), clock::process().wall());
    let (session, raw) = (flags.string("session"), flags.bool("json"));
    let lines = read_lines(&filepath::join(&[&config::data_dir(), DECISION_LOG_FILE]));
    let shown: Vec<Vec<u8>> = lines
        .into_iter()
        .filter_map(|line| {
            let entry: Entry = gojson::read(&line)?;
            let too_old = cutoff.is_some_and(|cutoff| entry.at() < cutoff);
            if too_old || !entry.session.starts_with(session) {
                return None;
            }
            Some(match raw {
                true => line,
                false => entry.describe().into_bytes(),
            })
        })
        .collect();
    print_lines(tail_lines(&shown, flags.int("tail")));
}

impl Entry {
    fn at(&self) -> SystemTime {
        self.at.unwrap_or_else(golang::zero_time)
    }

    fn describe(&self) -> String {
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
