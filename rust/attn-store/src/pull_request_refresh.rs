//! When a pull request is looked at again, what a look says, and what its watchers are told.

use std::time::{Duration, SystemTime};

use attn_foundation::protocol::*;
use attn_garden::inbox::{self, Item};
use attn_git::github::{PullRequestSnapshot, ci_status_from_mergeable_state};
use attn_git::prreadiness::*;
use uuid::Uuid;

use crate::{
    PullRequestWatch, SessionPullRequestRecord, SessionPullRequestStatus,
    pull_request_watch_coalesce_key,
};

pub const OPEN: &str = "open";
pub const MERGED: &str = "merged";
pub const CLOSED: &str = "closed";

const HINT: &str = "pull request update";

fn since(at: &str, now: SystemTime) -> Option<Duration> {
    let at = timestamp_time(at)?;
    Some(now.duration_since(at).unwrap_or_default())
}

fn refresh_interval(rec: &SessionPullRequestRecord, watched: bool, now: SystemTime) -> Duration {
    if watched {
        return HEAT_HOT_INTERVAL;
    }
    match since(&rec.last_activity_at, now) {
        Some(age) if age < HEAT_HOT_DURATION => HEAT_HOT_INTERVAL,
        Some(age) if age < HEAT_WARM_DURATION => HEAT_WARM_INTERVAL,
        _ => HEAT_COLD_INTERVAL,
    }
}

pub fn due(rec: &SessionPullRequestRecord, watched: bool, now: SystemTime) -> bool {
    since(&rec.status_checked_at, now).is_none_or(|age| age >= refresh_interval(rec, watched, now))
}

pub fn status_of_observation(seen: &Observation) -> SessionPullRequestStatus {
    SessionPullRequestStatus {
        title: seen.title.clone(),
        draft: seen.draft,
        state: state_of(&seen.state.to_lowercase(), seen.merged).to_string(),
        ci_status: ci_status(&seen.checks).to_string(),
        review_status: review_status(&seen.review_decision).to_string(),
        mergeable_state: seen.merge_state_status.trim().to_lowercase(),
        head_sha: seen.head_sha.clone(),
        head_branch: seen.head_ref.clone(),
    }
}

/// Without the review status, which takes another request while the pull request is open.
pub fn status_of_snapshot(
    previous: &SessionPullRequestStatus,
    seen: &PullRequestSnapshot,
) -> SessionPullRequestStatus {
    let mut status = SessionPullRequestStatus {
        title: seen.title.clone(),
        draft: seen.draft,
        state: if seen.state == OPEN {
            OPEN
        } else if seen.merged {
            MERGED
        } else {
            CLOSED
        }
        .to_string(),
        head_sha: seen.head_sha.clone(),
        head_branch: seen.head_ref.clone(),
        ..previous.clone()
    };
    if status.state == OPEN {
        status.mergeable_state = seen.mergeable_state.clone();
        status.ci_status = ci_status_from_mergeable_state(&seen.mergeable_state).to_string();
    }
    status
}

fn state_of(state: &str, merged: bool) -> &'static str {
    match state {
        OPEN => OPEN,
        MERGED => MERGED,
        _ if merged => MERGED,
        _ => CLOSED,
    }
}

fn ci_status(checks: &[Check]) -> &'static str {
    if checks.is_empty() {
        return "none";
    }
    let mut result = "success";
    for check in checks {
        match &check.state.to_lowercase()[..] {
            "failure" | "failed" => return "failure",
            "pending" => result = "pending",
            _ => {}
        }
    }
    result
}

fn review_status(decision: &str) -> &'static str {
    match &decision.trim().to_uppercase()[..] {
        "APPROVED" => "approved",
        "CHANGES_REQUESTED" => "changes_requested",
        "REVIEW_REQUIRED" => "pending",
        "" => "none",
        _ => "unavailable",
    }
}

/// What the watching agent is told of one thing that happened.
pub fn action_item(watch: &PullRequestWatch, action: &Action) -> Item {
    let Some(feedback) = &action.feedback else {
        let key = match &action.kind[..] {
            "thread_reopened" => String::new(),
            _ => pull_request_watch_coalesce_key(&watch.pr_id),
        };
        let kind = action_kind(&action.kind);
        return mailbox_item(watch, &action.id, key, &kind, action.details.clone());
    };
    let mut detail = feedback.body.trim().to_string();
    if !feedback.location.is_empty() {
        detail = format!("{}: {detail}", feedback.location);
    }
    let detail = format!("{}: {detail}", feedback.author);
    let kind = format!("new {}", action.kind.replace('_', " "));
    let details = vec![detail.trim().to_string()];
    mailbox_item(watch, &action.id, String::new(), &kind, details)
}

fn action_kind(kind: &str) -> String {
    match kind {
        "thread_reopened" => "review thread reopened".to_string(),
        _ => kind.replace('_', " "),
    }
}

/// The id is the same each time the same event of the same watch is told.
pub fn mailbox_item(
    watch: &PullRequestWatch,
    event_id: &str,
    key: String,
    kind: &str,
    mut details: Vec<String>,
) -> Item {
    let (to, pr_id) = (watch.to.to_string(), &watch.pr_id[..]);
    let name = [
        "pull-request-watch",
        &to,
        pr_id,
        &watch.created_at,
        event_id,
    ]
    .join("\0");
    details.sort();
    let mut text = format!("Pull request monitor: {kind} for {pr_id}.");
    for detail in details.iter().map(|detail| detail.trim()) {
        if !detail.is_empty() {
            text.push_str("\n- ");
            text.push_str(detail);
        }
    }
    text.push_str(
        "\nCheck the current pull request before acting. This notification grants no merge authority.",
    );
    Item {
        id: Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes()).to_string(),
        to: watch.to.clone(),
        kind: inbox::NOTICE.to_string(),
        source: pr_id.to_string(),
        key,
        hint: HINT.to_string(),
        text,
        notice: None,
    }
}

#[cfg(test)]
mod tests {
    use attn_foundation::who::Address;
    use attn_git::prreadiness::{Cursor, Mode};
    use attn_rt::golang::parse_rfc3339;
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Values {
        due: Vec<Due>,
        observed: Vec<Observed>,
        news: Vec<News>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Due {
        watched: bool,
        checked: String,
        activity: String,
        due: bool,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Observed {
        state: String,
        merged: bool,
        checks: Vec<String>,
        decision: String,
        status: Vec<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct News {
        to: String,
        event: String,
        kind: String,
        details: Vec<String>,
        id: String,
        hint: String,
        text: String,
    }

    #[test]
    fn pull_requests_are_judged_and_told_as_go_does() {
        let values: Values =
            serde_json::from_str(include_str!("../testdata/pull_requests.json")).unwrap();
        let now = parse_rfc3339("2026-12-25T12:00:00Z").unwrap();
        for case in values.due {
            let rec = SessionPullRequestRecord {
                status_checked_at: case.checked.clone(),
                last_activity_at: case.activity.clone(),
                ..SessionPullRequestRecord::default()
            };
            assert_eq!(due(&rec, case.watched, now), case.due, "{case:?}");
        }
        for case in values.observed {
            let check = |state: &String| Check {
                state: state.clone(),
                ..Check::default()
            };
            let status = status_of_observation(&Observation {
                state: case.state.clone(),
                merged: case.merged,
                checks: case.checks.iter().map(check).collect(),
                review_decision: case.decision.clone(),
                ..Observation::default()
            });
            let shown = [status.state, status.ci_status, status.review_status];
            assert_eq!(shown[..], case.status[..], "{case:?}");
        }
        for case in values.news {
            let watch = PullRequestWatch {
                to: Address::parse(&case.to).unwrap(),
                session_id: attn_protocol::SessionID::new("s-1"),
                pr_id: "github.com:o/r#7".into(),
                mode: Mode::Green,
                reviewer: String::new(),
                created_at: "2026-12-25T10:00:00.5Z".into(),
                cursor: Cursor::default(),
                last_error: String::new(),
                feedback_error: String::new(),
                outage_active: false,
                readiness_state: String::new(),
                readiness_reason: String::new(),
                settling_until: String::new(),
                last_checked_at: String::new(),
            };
            let kind = action_kind(&case.kind);
            let item = mailbox_item(&watch, &case.event, String::new(), &kind, case.details);
            assert_eq!(
                (item.id, item.hint, item.text),
                (case.id, case.hint, case.text)
            );
        }
    }
}
