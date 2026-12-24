//! What a session's monitor saw and did with it: the last observations, and a log line for each.

use std::collections::VecDeque;
use std::fmt::Write;
use std::time::{Duration, SystemTime};

use attn_rt::golang;

pub const DEFAULT_CAPACITY: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    Unsaid,
    Applied,
    Discarded,
    Vetoed,
    Skipped,
    Observed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Unsaid => "",
            Outcome::Applied => "applied",
            Outcome::Discarded => "discarded",
            Outcome::Vetoed => "vetoed",
            Outcome::Skipped => "skipped",
            Outcome::Observed => "observed",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Observation {
    pub source: String,
    pub claim: String,
    pub detail: String,
    pub cause: String,
    pub outcome: Outcome,
    pub reason: String,
    pub observed_at: Option<SystemTime>,
    pub recorded_at: Option<SystemTime>,
    pub repeats: usize,
}

impl Observation {
    fn same_evidence_as(&self, other: &Observation) -> bool {
        self.source == other.source
            && self.claim == other.claim
            && self.cause == other.cause
            && self.outcome == other.outcome
            && self.reason == other.reason
            && self.detail == other.detail
    }

    pub fn log_line(&self, session: &str) -> String {
        let mut line = format!(
            "state trace: session={session} source={} claim={} outcome={}",
            or_dash(&self.source),
            or_dash(&self.claim),
            or_dash(self.outcome.as_str())
        );
        let mut add = |part: std::fmt::Arguments| {
            let _ = line.write_fmt(part);
        };
        if !self.cause.is_empty() {
            add(format_args!(" cause={}", self.cause));
        }
        if !self.reason.is_empty() {
            add(format_args!(" reason={}", self.reason));
        }
        if !self.detail.is_empty() {
            add(format_args!(" detail={}", golang::quote(&self.detail)));
        }
        if let Some(observed) = self.observed_at {
            add(format_args!(
                " observed_at={}",
                golang::rfc3339_nano(observed)
            ));
            if let Some(recorded) = self.recorded_at {
                add(format_args!(" lag={}", lag(observed, recorded)));
            }
        }
        line
    }
}

fn lag(observed: SystemTime, recorded: SystemTime) -> String {
    let rounded = |lag| golang::round(lag, Duration::from_millis(1));
    match recorded.duration_since(observed) {
        Ok(lag) => golang::duration_string(rounded(lag)),
        Err(ahead) => match rounded(ahead.duration()) {
            Duration::ZERO => golang::duration_string(Duration::ZERO),
            ahead => format!("-{}", golang::duration_string(ahead)),
        },
    }
}

fn or_dash(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
}

pub struct Ring {
    items: VecDeque<Observation>,
    capacity: usize,
}

impl Ring {
    pub fn new(capacity: usize) -> Ring {
        Ring {
            items: VecDeque::new(),
            capacity,
        }
    }

    pub fn snapshot(&self) -> Vec<Observation> {
        self.items.iter().cloned().collect()
    }

    pub fn record(&mut self, obs: Observation) {
        if let Some(last) = self.items.back_mut()
            && last.same_evidence_as(&obs)
        {
            last.repeats += 1;
            last.recorded_at = obs.recorded_at;
            last.observed_at = obs.observed_at;
            return;
        }
        if self.items.len() == self.capacity {
            self.items.pop_front();
        }
        self.items.push_back(obs);
    }
}
