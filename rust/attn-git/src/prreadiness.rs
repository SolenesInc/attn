//! Go's internal/prreadiness: whether a pull request is ready, and what changed since the last look.

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, SystemTime};

use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::error::Error;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Green,
    Codex,
    FormalReview,
    /// What a stored watch may say and this version does not know.
    Unknown(String),
}

impl Mode {
    pub fn stored(value: &str) -> Mode {
        match value {
            "green" => Mode::Green,
            "codex" => Mode::Codex,
            "formal-review" => Mode::FormalReview,
            _ => Mode::Unknown(value.into()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Mode::Green => "green",
            Mode::Codex => "codex",
            Mode::FormalReview => "formal-review",
            Mode::Unknown(value) => value,
        }
    }
}

pub const CODEX_ACTOR: &str = "chatgpt-codex-connector[bot]";
pub const CODEX_SETTLE: Duration = Duration::from_secs(30);

fn invalid_mode(value: &str) -> Error {
    let value = quote(value);
    Error::new(format!(
        "mode {value} is invalid; use green, codex, or formal-review"
    ))
}

pub fn parse_mode(value: &str) -> Result<Mode> {
    let mode = to_lower(value).trim().to_string();
    if mode.is_empty() {
        return Ok(Mode::Green);
    }
    match Mode::stored(&mode) {
        Mode::Unknown(_) => Err(invalid_mode(value)),
        mode => Ok(mode),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OwnComments {
    #[default]
    Quiet,
    Ring,
}

impl OwnComments {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnComments::Quiet => "quiet",
            OwnComments::Ring => "ring",
        }
    }
}

pub fn parse_own_comments(value: &str) -> Result<OwnComments> {
    match to_lower(value).trim() {
        "" | "quiet" => Ok(OwnComments::Quiet),
        "ring" => Ok(OwnComments::Ring),
        _ => Err(Error::new(format!(
            "{} is not a choice for your own pull request comments; use quiet or ring",
            quote(value)
        ))),
    }
}

pub fn validate_config(mode: &Mode, reviewer: &str) -> Result<()> {
    if let Mode::Unknown(value) = mode {
        return Err(invalid_mode(value));
    }
    if !reviewer.trim().is_empty() && *mode != Mode::FormalReview {
        return Err(Error::new(
            "--reviewer is only valid with --mode formal-review",
        ));
    }
    Ok(())
}

/// Go's time.Time in JSON, whose zero time is written too.
pub(crate) mod go_time {
    use std::time::SystemTime;

    use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(
        time: &Option<SystemTime>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&rfc3339_nano(time.unwrap_or_else(zero_time)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<SystemTime>, D::Error> {
        let Some(text) = Option::<String>::deserialize(deserializer)? else {
            return Ok(None);
        };
        let time = parse_rfc3339(&text)
            .ok_or_else(|| de::Error::custom(format!("{text:?} is not a time as RFC 3339")))?;
        Ok(Some(time).filter(|time| *time != zero_time()))
    }
}

fn null_as_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub id: String,
    pub name: String,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeedbackItem {
    pub id: String,
    pub kind: String,
    pub author: String,
    #[serde(skip)]
    pub by_viewer: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub location: String,
    #[serde(with = "go_time")]
    pub created_at: Option<SystemTime>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadState {
    pub id: String,
    pub resolved: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(skip)]
    pub by_viewer: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub location: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewOpinion {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub actor: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Observation {
    pub number: i64,
    pub url: String,
    pub title: String,
    #[serde(skip)]
    pub viewer_authored: bool,
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub head_sha: String,
    pub head_ref: String,
    pub merge_state_status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub review_decision: String,
    pub codex_thumbs_up: bool,
    pub codex_eyes: bool,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub review_opinions: Vec<ReviewOpinion>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub requested_reviewers: Vec<String>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub checks: Vec<Check>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub feedback: Vec<FeedbackItem>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub threads: Vec<ThreadState>,
    pub feedback_complete: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    pub initialized: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub feedback_baseline_pending: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub head_sha: String,
    #[serde(with = "go_time")]
    pub head_observed_at: Option<SystemTime>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub seen_feedback_ids: Vec<String>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub thread_states: BTreeMap<String, bool>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub thread_generations: BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_action: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub action_generation: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_review_decision: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evaluation {
    pub state: String,
    pub reason: String,
    pub description: String,
    #[serde(with = "go_time", skip_serializing_if = "Option::is_none")]
    pub settling_until: Option<SystemTime>,
}

pub const STATE_READY: &str = "ready";
pub const STATE_WAITING: &str = "waiting";
pub const STATE_BLOCKED: &str = "blocked";
pub const STATE_MERGED: &str = "merged";
pub const STATE_CLOSED: &str = "closed";
pub const STATE_UNKNOWN: &str = "unknown";

pub const REASON_MERGED: &str = "pull_request_merged";
pub const REASON_CLOSED: &str = "pull_request_closed";

fn is(state: &str, reason: &str, description: impl Into<String>) -> Evaluation {
    Evaluation {
        state: state.into(),
        reason: reason.into(),
        description: description.into(),
        settling_until: None,
    }
}

fn normalized(value: &str) -> String {
    value.trim().to_uppercase()
}

/// The cursor comes back with the head it has now seen.
pub fn evaluate(
    observation: &Observation,
    mode: &Mode,
    reviewer: &str,
    mut cursor: Cursor,
    now: SystemTime,
) -> (Evaluation, Cursor) {
    if !observation.head_sha.is_empty() && observation.head_sha != cursor.head_sha {
        cursor.head_sha = observation.head_sha.clone();
        cursor.head_observed_at = Some(now);
        if !cursor.last_action.is_empty() {
            cursor.action_generation += 1;
        }
        cursor.last_action.clear();
    }
    let evaluation = match stopped(observation) {
        Some(evaluation) => evaluation,
        None => match mode {
            Mode::Green => is(
                STATE_READY,
                "green",
                "GitHub reports the pull request ready to merge or enqueue",
            ),
            Mode::Codex => codex(
                observation,
                *cursor.head_observed_at.get_or_insert(now),
                now,
            ),
            Mode::FormalReview if reviewer.trim().is_empty() => any_review(observation),
            Mode::FormalReview => review_of(observation, reviewer),
            Mode::Unknown(_) => is(STATE_UNKNOWN, "mode_unknown", "readiness mode is unknown"),
        },
    };
    (evaluation, cursor)
}

/// Why the pull request is not ready whatever the mode is.
fn stopped(observation: &Observation) -> Option<Evaluation> {
    let state = to_lower(observation.state.trim());
    if observation.merged || state == STATE_MERGED {
        return Some(is(STATE_MERGED, REASON_MERGED, "pull request merged"));
    }
    if state == STATE_CLOSED {
        return Some(is(STATE_CLOSED, REASON_CLOSED, "pull request closed"));
    }
    if state != "open" {
        return Some(is(
            STATE_UNKNOWN,
            "pull_request_state_unknown",
            "GitHub returned an unknown pull request state",
        ));
    }
    if observation.draft {
        return Some(is(STATE_BLOCKED, "draft", "pull request is a draft"));
    }
    if observation.head_sha.is_empty() {
        return Some(is(
            STATE_UNKNOWN,
            "head_unknown",
            "GitHub returned no pull request head",
        ));
    }
    let blocked = |reason, description| Some(is(STATE_BLOCKED, reason, description));
    match &normalized(&observation.merge_state_status)[..] {
        "CLEAN" | "HAS_HOOKS" => None,
        "BLOCKED" => blocked(
            "repository_policy_blocked",
            "GitHub reports the pull request blocked by repository policy",
        ),
        "BEHIND" => blocked("behind_base", "the pull request branch is behind its base"),
        "DIRTY" => blocked("merge_conflict", "the pull request has merge conflicts"),
        "UNSTABLE" => blocked("checks_not_green", "one or more checks are not green"),
        "DRAFT" => blocked("draft", "pull request is a draft"),
        "" | "UNKNOWN" => Some(is(
            STATE_UNKNOWN,
            "merge_state_unknown",
            "GitHub has not determined the pull request merge state",
        )),
        _ => blocked(
            "merge_state_unknown",
            "GitHub returned an unknown pull request merge state",
        ),
    }
}

fn codex(observation: &Observation, observed_at: SystemTime, now: SystemTime) -> Evaluation {
    let deadline = observed_at + CODEX_SETTLE;
    if now < deadline {
        let description = "waiting for the Codex review signal to settle";
        return Evaluation {
            settling_until: Some(deadline),
            ..is(STATE_WAITING, "codex_settling", description)
        };
    }
    if observation.codex_eyes {
        return is(
            STATE_WAITING,
            "codex_reviewing",
            "Codex is reviewing the pull request",
        );
    }
    if observation.codex_thumbs_up {
        return is(
            STATE_READY,
            "codex_approved_best_effort",
            "Codex has a current thumbs-up reaction (best effort)",
        );
    }
    is(
        STATE_WAITING,
        "codex_approval_missing",
        "waiting for a Codex thumbs-up reaction",
    )
}

fn any_review(observation: &Observation) -> Evaluation {
    match &normalized(&observation.review_decision)[..] {
        "APPROVED" => is(
            STATE_READY,
            "formal_review_approved",
            "GitHub reports the pull request approved",
        ),
        "CHANGES_REQUESTED" => is(
            STATE_WAITING,
            "changes_requested",
            "a formal review requested changes",
        ),
        "REVIEW_REQUIRED" => is(
            STATE_WAITING,
            "review_required",
            "GitHub reports that a review is required",
        ),
        "" => is(
            STATE_WAITING,
            "formal_approval_missing",
            "waiting for a formal approval",
        ),
        _ => is(
            STATE_UNKNOWN,
            "review_decision_unknown",
            "GitHub returned an unknown review decision",
        ),
    }
}

fn review_of(observation: &Observation, reviewer: &str) -> Evaluation {
    let mut requested = observation.requested_reviewers.iter();
    if requested.any(|actor| same_actor(actor, reviewer)) {
        return is(
            STATE_WAITING,
            "selected_reviewer_requested",
            format!("waiting for {reviewer} to review the pull request"),
        );
    }
    let mut opinions = observation.review_opinions.iter();
    let opinion = opinions.find(|opinion| same_actor(&opinion.actor, reviewer));
    let state = opinion.map(|opinion| normalized(&opinion.state));
    match &state.unwrap_or_default()[..] {
        "APPROVED" => is(
            STATE_READY,
            "selected_reviewer_approved",
            format!("{reviewer} approved the pull request"),
        ),
        "CHANGES_REQUESTED" => is(
            STATE_WAITING,
            "changes_requested",
            format!("{reviewer} requested changes"),
        ),
        "DISMISSED" => is(
            STATE_WAITING,
            "review_dismissed",
            format!("{reviewer}'s review was dismissed"),
        ),
        "" => is(
            STATE_WAITING,
            "selected_reviewer_approval_missing",
            format!("waiting for {reviewer} to approve"),
        ),
        _ => is(
            STATE_UNKNOWN,
            "selected_reviewer_opinion_unknown",
            "GitHub returned an unknown selected-reviewer opinion",
        ),
    }
}

fn same_actor(left: &str, right: &str) -> bool {
    let normal = |value: &str| {
        let value = to_lower(value.trim());
        value.strip_suffix("[bot]").unwrap_or(&value).to_string()
    };
    normal(left) == normal(right)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    pub kind: String,
    pub id: String,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub details: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<FeedbackItem>,
}

fn none_as_null<S: serde::Serializer>(
    actions: &[Action],
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    Some(actions)
        .filter(|actions| !actions.is_empty())
        .serialize(serializer)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Transition {
    pub evaluation: Evaluation,
    pub cursor: Cursor,
    #[serde(serialize_with = "none_as_null")]
    pub actions: Vec<Action>,
}

pub fn advance(
    cursor: &Cursor,
    observation: &Observation,
    mode: &Mode,
    reviewer: &str,
    own_comments: OwnComments,
    now: SystemTime,
) -> Transition {
    let (evaluation, mut next) = evaluate(observation, mode, reviewer, cursor.clone(), now);
    let mut seen: HashSet<&str> = cursor.seen_feedback_ids.iter().map(|id| &id[..]).collect();
    let mut actions = Vec::new();
    let baseline_pending = !cursor.initialized || cursor.feedback_baseline_pending;
    let quiet = own_comments == OwnComments::Quiet;
    if !baseline_pending && observation.feedback_complete {
        for item in &observation.feedback {
            if item.id.is_empty() || seen.contains(&item.id[..]) || (quiet && item.by_viewer) {
                continue;
            }
            actions.push(Action {
                kind: item.kind.clone(),
                id: format!("feedback:{}", item.id),
                details: Vec::new(),
                feedback: Some(item.clone()),
            });
        }
        for thread in &observation.threads {
            if thread.resolved || cursor.thread_states.get(&thread.id) != Some(&true) {
                continue;
            }
            let generation = next.thread_generations.entry(thread.id.clone());
            let generation = generation.or_default();
            *generation += 1;
            if quiet && thread.by_viewer && observation.viewer_authored {
                continue;
            }
            let details = [&thread.author, &thread.location, &thread.body];
            let details = details.map(|detail| detail.trim().to_string());
            actions.push(Action {
                kind: "thread_reopened".into(),
                id: format!("thread:{}:{generation}", thread.id),
                details: details
                    .into_iter()
                    .filter(|detail| !detail.is_empty())
                    .collect(),
                feedback: None,
            });
        }
    }
    if observation.feedback_complete {
        for item in &observation.feedback {
            if !item.id.is_empty() && seen.insert(&item.id) {
                next.seen_feedback_ids.push(item.id.clone());
            }
        }
        next.seen_feedback_ids.sort();
        for thread in observation
            .threads
            .iter()
            .filter(|thread| !thread.id.is_empty())
        {
            next.thread_states
                .insert(thread.id.clone(), thread.resolved);
        }
        next.feedback_baseline_pending = false;
    } else if !cursor.initialized {
        next.feedback_baseline_pending = true;
    }

    let current = current_action(observation, &evaluation);
    let fingerprint = current
        .as_ref()
        .map(|(kind, details)| format!("{kind}\0{}", details.join("\0")));
    if fingerprint.as_ref() != Some(&next.last_action) {
        if !next.last_action.is_empty() {
            next.action_generation += 1;
        }
        if let (Some((kind, details)), Some(fingerprint)) = (current, &fingerprint) {
            actions.push(Action {
                kind: kind.into(),
                id: format!("action:{}:{fingerprint}", next.action_generation),
                details,
                feedback: None,
            });
        }
        next.last_action = fingerprint.unwrap_or_default();
    }
    next.last_review_decision = normalized(&observation.review_decision);
    next.initialized = true;
    Transition {
        evaluation,
        cursor: next,
        actions,
    }
}

fn current_action(
    observation: &Observation,
    evaluation: &Evaluation,
) -> Option<(&'static str, Vec<String>)> {
    if observation.merged || evaluation.state == STATE_MERGED {
        return Some(("merged", Vec::new()));
    }
    if evaluation.state == STATE_CLOSED {
        return Some(("closed", Vec::new()));
    }
    let failing = |state: &str| equal_fold(state, "failure") || equal_fold(state, "failed");
    let checks = observation.checks.iter();
    let mut failed: Vec<String> = checks
        .filter(|check| failing(&check.state))
        .map(|check| check.name.clone())
        .collect();
    if !failed.is_empty() {
        failed.sort();
        return Some(("checks_failed", failed));
    }
    let requested = |state: &str| equal_fold(state, "CHANGES_REQUESTED");
    let opinions = observation.review_opinions.iter();
    let opinions: Vec<&ReviewOpinion> = opinions
        .filter(|opinion| requested(&opinion.state))
        .collect();
    if requested(&observation.review_decision) || !opinions.is_empty() {
        let mut details: Vec<String> = opinions
            .into_iter()
            .map(|opinion| (opinion.actor.trim(), opinion.body.trim()))
            .filter(|(_, body)| !body.is_empty())
            .map(|(actor, body)| match actor {
                "" => body.into(),
                _ => format!("{actor}: {body}"),
            })
            .collect();
        details.sort();
        return Some(("changes_requested", details));
    }
    if evaluation.state == STATE_READY {
        return Some(("ready", vec![evaluation.reason.clone()]));
    }
    None
}

/// What a watch keeps when its mode changes.
pub fn preserve_feedback_cursor(cursor: &Cursor) -> Cursor {
    Cursor {
        initialized: cursor.initialized,
        feedback_baseline_pending: cursor.feedback_baseline_pending,
        seen_feedback_ids: cursor.seen_feedback_ids.clone(),
        thread_states: cursor.thread_states.clone(),
        thread_generations: cursor.thread_generations.clone(),
        ..Cursor::default()
    }
}
