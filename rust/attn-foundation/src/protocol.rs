//! What Go's package adds by hand to the wire types, which are attn_protocol's.

use std::time::{Duration, SystemTime};

use attn_protocol::{Command, DelegateMessage, Harness, HarnessAdapter};
use attn_rt::golang::{self, quote};
use serde::de::Error;
use serde::{Deserialize, Deserializer};

mod binaryframe;
mod refusal;

pub use binaryframe::*;
pub use refusal::*;

pub const MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES: usize = 32 << 20;
pub const MAX_GARDEN_LOOKUP_IDS: usize = 200;

pub const ERROR_CODE_QUICK_CAPTURE_NOT_FOUND: &str = "quick_capture_not_found";

pub const CAPABILITY_BROWSER_HOST: &str = "browser_host";
pub const CAPABILITY_BINARY_PTY_OUTPUT: &str = "binary_pty_output";
pub const CAPABILITY_KITTY_IMAGES: &str = "kitty_images";

pub const AGENT_SHELL: &str = "shell";

pub const PR_STATE_WAITING: &str = "waiting";
pub const PR_REASON_READY_TO_MERGE: &str = "ready_to_merge";
pub const PR_REASON_CI_FAILED: &str = "ci_failed";
pub const PR_REASON_CHANGES_REQUESTED: &str = "changes_requested";
pub const PR_REASON_REVIEW_NEEDED: &str = "review_needed";

pub const HEAT_HOT_DURATION: Duration = Duration::from_mins(3);
pub const HEAT_WARM_DURATION: Duration = Duration::from_mins(10);
pub const HEAT_HOT_INTERVAL: Duration = Duration::from_secs(30);
pub const HEAT_WARM_INTERVAL: Duration = Duration::from_mins(2);
pub const HEAT_COLD_INTERVAL: Duration = Duration::from_mins(10);

/// Kinds of markdown annotation the daemon formats differently.
pub const MARKDOWN_ANNOTATION_COMMENT: &str = "comment";
pub const MARKDOWN_ANNOTATION_DELETION: &str = "deletion";
pub const MARKDOWN_ANNOTATION_GLOBAL: &str = "global";
pub const MARKDOWN_ANNOTATION_QUESTION: &str = "question";
pub const MARKDOWN_ANNOTATION_EDIT: &str = "edit";

/// Verdicts a review send carries.
pub const REVIEW_VERDICT_APPROVE: &str = "approve";
pub const REVIEW_VERDICT_REQUEST_CHANGES: &str = "request_changes";
pub const REVIEW_VERDICT_COMMENT: &str = "comment";

pub const SESSION_KIND_CHAT: &str = "chat";
pub const SESSION_KIND_TERMINAL: &str = "terminal";

const RETIRED_DELEGATE_FIELDS: [&str; 9] = [
    "brief",
    "ticket_id",
    "confirm",
    "placement",
    "workspace_id",
    "worktree",
    "plot",
    "handover",
    "preferences_revision",
];
const RETIRED_DELEGATE_POLICIES: [&str; 2] = ["approval_policy", "sandbox_mode"];

/// The delegate command, which refuses the fields of its earlier forms by name.
pub struct Delegate(pub DelegateMessage);

impl Command for Delegate {
    const CMD: &'static str = DelegateMessage::CMD;
}

impl<'de> Deserialize<'de> for Delegate {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Delegate, D::Error> {
        let fields = serde_json::Map::deserialize(from)?;
        let held = |names: &[&str]| {
            let name = names.iter().find(|name| fields.contains_key(**name));
            name.map(|name| quote(name))
        };
        if let Some(name) = held(&RETIRED_DELEGATE_FIELDS) {
            return Err(D::Error::custom(format!(
                "delegate field {name} is retired; use assignment, cwd, and checkout"
            )));
        }
        if let Some(name) = held(&RETIRED_DELEGATE_POLICIES) {
            return Err(D::Error::custom(format!(
                "delegate field {name} is retired; attn has no per-delegation approval policy or sandbox mode"
            )));
        }
        let message = serde_json::from_value(fields.into());
        message.map(Delegate).map_err(D::Error::custom)
    }
}

pub fn harness_adapter<'a>(harness: &'a Harness, kind: &str) -> Option<&'a HarnessAdapter> {
    let adapter = match kind {
        SESSION_KIND_CHAT => &harness.chat,
        _ => &harness.terminal,
    };
    adapter.as_ref()
}

pub fn harness_available(harness: &Harness) -> bool {
    let adapters = harness.terminal.iter().chain(&harness.chat);
    adapters.into_iter().any(HarnessAdapter::available)
}

/// Nanoseconds, for a duration in Go's words or in days, such as 1.5d.
pub fn parse_duration(text: &str) -> Result<i64, String> {
    let text = text.trim();
    if let Some(days) = text.strip_suffix('d')
        && let Ok(hours) = golang::parse_duration_nanos(&format!("{days}h"))
    {
        return Ok(hours.wrapping_mul(24));
    }
    golang::parse_duration_nanos(text)
}

pub fn chat_sign_in_running(phase: &str) -> bool {
    phase == "waiting"
}

/// None for an empty text, one that holds no time, and Go's zero time.
pub fn timestamp_time(timestamp: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(timestamp).filter(|at| *at != golang::zero_time())
}

pub fn timestamp(at: SystemTime) -> String {
    if at == golang::zero_time() {
        return String::new();
    }
    golang::rfc3339_nano(at)
}

const PR_HOST: &str = "github.com";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrId {
    pub host: String,
    pub repo: String,
    pub number: i64,
}

impl PrId {
    pub fn parse(id: &str) -> Result<PrId, String> {
        let id = id.trim();
        if id.is_empty() {
            return Err("empty PR id".into());
        }
        let (left, number) = match id.rsplit_once('#') {
            Some((left, number)) if !left.is_empty() && !number.is_empty() => (left, number),
            _ => return Err(format!("invalid PR id: {id}")),
        };
        let parsed = number.parse();
        let number = parsed.map_err(|_| format!("invalid PR number: {number}"))?;
        let (host, repo) = match left.split_once(':') {
            Some((host, repo))
                if !host.is_empty() && (host.contains('.') || !host.contains('/')) =>
            {
                (host, repo)
            }
            _ => (PR_HOST, left),
        };
        if !repo.contains('/') {
            return Err(format!("invalid PR repo: {repo}"));
        }
        Ok(PrId {
            host: host.to_string(),
            repo: repo.to_string(),
            number,
        })
    }
}

pub fn format_pr_id(host: &str, repo: &str, number: i64) -> String {
    let host = if host.is_empty() { PR_HOST } else { host };
    format!("{host}:{repo}#{number}")
}
