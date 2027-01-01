use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use attn_protocol::SessionState;
use attn_protocol::go_values::{STATUS_HARVESTED, STATUS_WITHERED};
use serde::Serialize;

use super::log::write_probabilities;
use super::{Background, Cost, Facts, Failure, Launch, Recipient, WakeKind};
use crate::names::names;

names! {
    pub enum Kind {
        Open = "open",
        Quiet = "quiet",
        Finished = "finished",
        Unsure = "unsure",
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Verdict {
    #[serde(rename = "verdict")]
    pub kind: Kind,
    pub decider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Failure>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fallback_reason: String,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        serialize_with = "write_probabilities"
    )]
    pub probabilities: BTreeMap<String, f64>,
    #[serde(skip)]
    pub latency: Duration,
    #[serde(skip)]
    pub cost: Cost,
}

pub const DECIDER_NONE: &str = "none";

impl Verdict {
    pub fn new(kind: Kind, decider: impl Into<String>, reason: impl Into<String>) -> Verdict {
        Verdict {
            kind,
            decider: decider.into(),
            label: None,
            reason: reason.into(),
            failure: None,
            fallback: None,
            fallback_reason: String::new(),
            probabilities: BTreeMap::new(),
            latency: Duration::ZERO,
            cost: Cost::default(),
        }
    }
}

names! {
    pub enum Label {
        UnreadReport = "unread report",
        AsksYou = "asks you",
        NothingWakesIt = "nothing wakes it",
        StuckWait = "stuck wait",
        Finished = "finished",
    }
}

// 22 of 22 background waits judged under 30 min were quiet (round 2), and 149 of 1,923 background waits
// ran past 20 min (stuck_working.md), where the first elapsed checkpoint looks at them.
const YOUNG_BACKGROUND_TASK: Duration = Duration::from_mins(20);

// As long as an agent rests after a stop before attn judges it: most messages to an agent come within that time
// (quiet-stop-report.md on s-95qsxv).
const READ_REST: Duration = Duration::from_mins(15);

struct Rule {
    decider: &'static str,
    kind: Kind,
    label: Option<Label>,
    reason: &'static str,
    holds: fn(&Facts) -> bool,
}

const RULE_DELEGATE_FINISHED: &str = "rule:delegate_finished";

const RULE_RESULT_UNREAD: &str = "rule:result_unread";

const RULE_RESULT_JUST_READ: &str = "rule:result_just_read";

const RULE_MAIL_WAITS: &str = "rule:mail_waits";

const RULE_REPORTED_ABOVE: &str = "rule:reported_above";

const RULE_WAKE_REGISTERED: &str = "rule:wake_registered";

const RULES: [Rule; 10] = [
    Rule {
        decider: "rule:tool_open",
        kind: Kind::Open,
        label: Some(Label::AsksYou),
        reason: "a question or an approval waits on the user",
        holds: |facts| facts.open_tool.is_some(),
    },
    Rule {
        decider: "rule:turn_owed",
        kind: Kind::Open,
        label: Some(Label::UnreadReport),
        reason: "the agent's turn is already open to the user",
        holds: |facts| facts.turn_owed,
    },
    Rule {
        decider: "rule:ask_open",
        kind: Kind::Open,
        label: Some(Label::AsksYou),
        reason: "an ask from the agent waits on the user",
        holds: has_open_ask,
    },
    Rule {
        decider: RULE_RESULT_UNREAD,
        kind: Kind::Quiet,
        label: None,
        reason: "the stake is done, and the agent above has not read the result yet",
        holds: result_unread,
    },
    Rule {
        decider: RULE_MAIL_WAITS,
        kind: Kind::Quiet,
        label: None,
        reason: "the stake is done, and the agent has mail to read",
        holds: mail_waits,
    },
    Rule {
        decider: RULE_RESULT_JUST_READ,
        kind: Kind::Quiet,
        label: None,
        reason: "the stake is done, and the agent above read the result under 15 min ago",
        holds: |facts| read_rest_left(facts).is_some(),
    },
    Rule {
        decider: RULE_DELEGATE_FINISHED,
        kind: Kind::Finished,
        label: Some(Label::Finished),
        reason: "the stake is done, nothing runs, and the dispatcher watches it",
        holds: delegate_finished,
    },
    Rule {
        decider: "rule:background_young",
        kind: Kind::Quiet,
        label: None,
        reason: "a background task started under 20 min ago",
        holds: young_background,
    },
    Rule {
        decider: RULE_WAKE_REGISTERED,
        kind: Kind::Quiet,
        label: None,
        reason: "something registered will wake the agent",
        holds: wake_registered,
    },
    Rule {
        decider: RULE_REPORTED_ABOVE,
        kind: Kind::Quiet,
        label: None,
        reason: "the agent above started this agent and has the result",
        holds: reported_above,
    },
];

pub fn rules(facts: &Facts) -> Verdict {
    match RULES.iter().find(|rule| (rule.holds)(facts)) {
        Some(rule) => Verdict {
            label: rule.label,
            ..Verdict::new(rule.kind, rule.decider, rule.reason)
        },
        None => Verdict::new(Kind::Unsure, DECIDER_NONE, "no rule decides"),
    }
}

pub fn closes_agent(decider: &str) -> bool {
    decider == RULE_DELEGATE_FINISHED
}

/// Whether the session was quiet only for something that has ended since.
pub fn quiet_reason_ended(decider: &str, facts: &Facts) -> bool {
    let ends = decider == RULE_WAKE_REGISTERED || waits_for_a_reader(decider);
    ends && rules(facts).decider != decider
}

/// Whether the session was quiet only until mail is read, its own or what came of its work.
pub fn waits_for_a_reader(decider: &str) -> bool {
    [RULE_RESULT_UNREAD, RULE_RESULT_JUST_READ, RULE_MAIL_WAITS].contains(&decider)
}

/// How long a finished worker still stays open after its result was read.
pub fn read_rest_left(facts: &Facts) -> Option<Duration> {
    let read_for = facts.done_worker.as_ref()?.read_for?.0;
    let left = READ_REST.checked_sub(read_for)?;
    (!left.is_zero()).then_some(left)
}

/// Whether an ask of the agent waits that nobody but the user can bring to an answer.
pub fn has_open_ask(facts: &Facts) -> bool {
    let mut wakes = facts.wakes.iter();
    wakes.any(|wake| wake.kind == WakeKind::Ask && !wake.through_bot)
}

pub fn session_active(state: &SessionState) -> bool {
    matches!(
        state,
        SessionState::Working
            | SessionState::Launching
            | SessionState::Scheduled
            | SessionState::Recoverable
    )
}

fn result_unread(facts: &Facts) -> bool {
    let worker = facts.done_worker.as_ref();
    worker.is_some_and(|worker| worker.unread)
}

fn mail_waits(facts: &Facts) -> bool {
    let worker = facts.done_worker.as_ref();
    worker.is_some_and(|worker| worker.mail_waits)
}

fn delegate_finished(facts: &Facts) -> bool {
    let done = |status: &str| status == STATUS_HARVESTED || status == STATUS_WITHERED;
    let worker = facts.done_worker.as_ref();
    let untold = worker.is_some_and(|worker| worker.background_untold);
    facts.launch == Launch::ByDelegation
        && facts
            .stake
            .as_ref()
            .is_some_and(|stake| done(&stake.status))
        && (facts.background.none() || untold)
        && !facts.delegates.iter().any(|delegate| delegate.live)
        && !facts.wakes.iter().any(|wake| wake.through_bot)
        && facts.result_goes_to == Recipient::Dispatcher
}

fn reported_above(facts: &Facts) -> bool {
    facts.launch == Launch::ByUser
        && facts.result_goes_to == Recipient::Dispatcher
        && !session_active(&facts.state)
}

fn young_background(facts: &Facts) -> bool {
    let Background::Reported(tasks) = &facts.background else {
        return false;
    };
    tasks.iter().any(|task| task.age.0 < YOUNG_BACKGROUND_TASK)
}

fn wake_registered(facts: &Facts) -> bool {
    let reports = facts.delegates.iter().any(|delegate| {
        let active = delegate.active || session_active(&delegate.state);
        delegate.live && delegate.reports_here && active
    });
    let watched = facts.watched_prs.iter().any(|pr| pr.state == "open");
    let woken = facts.wakes.iter().any(|wake| match wake.kind {
        WakeKind::Wait | WakeKind::Snooze => true,
        WakeKind::WatchedSeed => wake.tender_active.unwrap_or_else(|| {
            wake.tender_live == Some(true) && session_active(&wake.tender_state)
        }),
        WakeKind::Ask => wake.through_bot,
    });
    reports || watched || woken
}

impl fmt::Display for Verdict {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(to)?;
        if let Some(label) = self.label {
            write!(to, " ({label})")?;
        }
        write!(to, " by {}: {}", self.decider, self.reason)?;
        if let Some(fallback) = self.fallback {
            write!(to, " (fallback {fallback}: {})", self.fallback_reason)?;
        }
        Ok(())
    }
}

/// The names of the rules, in the order they are tried.
pub fn rule_names() -> impl Iterator<Item = &'static str> {
    RULES.iter().map(|rule| &rule.decider["rule:".len()..])
}
