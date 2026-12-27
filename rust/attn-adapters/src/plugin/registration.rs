//! What a plugin says of itself when it connects, and what of that attn takes.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_rt::golang::{duration_string, quote, text::to_lower};

pub const BEFORE_CREATE: &str = "worktree.before_create";
pub const CREATE_PROVIDER: &str = "worktree.create";
pub const AFTER_CREATE: &str = "worktree.after_create";
pub const DELETE: &str = "worktree.delete";
pub const CAPTURE: &str = "worktree.capture";
pub const RESTORE: &str = "worktree.restore";
pub const SURFACES: [&str; 6] = [
    BEFORE_CREATE,
    CREATE_PROVIDER,
    AFTER_CREATE,
    DELETE,
    CAPTURE,
    RESTORE,
];

// Go's own limits.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAKING_TIMEOUT: Duration = Duration::from_mins(2);
pub const MAX_TIMEOUT: Duration = Duration::from_mins(30);
const LOGGED_BYTES: usize = 500;

pub fn default_timeout(surface: &str) -> Duration {
    match surface {
        CREATE_PROVIDER | RESTORE => MAKING_TIMEOUT,
        _ => CALL_TIMEOUT,
    }
}

pub fn log_value(value: &str) -> String {
    let value = value.trim();
    match value.as_bytes().get(..LOGGED_BYTES) {
        Some(start) if value.len() > LOGGED_BYTES => {
            format!("{}...(truncated)", String::from_utf8_lossy(start))
        }
        _ => value.into(),
    }
}

const CAPABILITIES: [&str; 18] = [
    "resume",
    "resume_availability",
    "yolo",
    "initial_prompt",
    "classifier",
    "state_reporting",
    "pending_approval",
    "message_delivery",
    "attributed_input",
    "safe_during_question",
    "compaction",
    "model_pin",
    "model_discovery",
    "effort_pin",
    "model_efforts",
    "launch_instructions",
    "pull_request_reporting",
    "agent_tools",
];

const NEED_MESSAGE_DELIVERY: [&str; 3] = ["attributed_input", "safe_during_question", "compaction"];

pub fn lookup_name(agent: &str) -> String {
    to_lower(agent).trim().into()
}

pub fn surfaces_with_timeouts(
    values: &[String],
    timeouts_ms: &BTreeMap<String, Option<i64>>,
) -> Result<BTreeMap<String, Duration>, String> {
    let named = values
        .iter()
        .map(|value| value.trim())
        .filter(|surface| !surface.is_empty());
    let mut surfaces: BTreeMap<String, Duration> = named
        .map(|surface| (surface.into(), default_timeout(surface)))
        .collect();
    if let Some(unknown) = surfaces
        .keys()
        .find(|surface| !SURFACES.contains(&surface.as_str()))
    {
        return Err(format!("unsupported plugin surface {}", quote(unknown)));
    }
    if surfaces.contains_key(CAPTURE) != surfaces.contains_key(RESTORE) {
        return Err(format!(
            "a plugin handles {CAPTURE} and {RESTORE} together or neither"
        ));
    }
    for (surface, ms) in timeouts_ms {
        let named = quote(surface);
        let Some(timeout) = surfaces.get_mut(surface) else {
            return Err(format!(
                "surface_timeouts_ms names {named}, which the plugin does not handle"
            ));
        };
        let ms = ms.unwrap_or_default();
        *timeout = u64::try_from(ms)
            .ok()
            .map(Duration::from_millis)
            .filter(|limit| !limit.is_zero() && *limit <= MAX_TIMEOUT)
            .ok_or_else(|| {
                let most = duration_string(MAX_TIMEOUT);
                format!(
                    "surface_timeouts_ms for {named} is {ms}ms, want more than 0 and at most {most}"
                )
            })?;
    }
    Ok(surfaces)
}

/// Empty for a name that no agent can have.
pub fn normalize_agent(value: &str) -> String {
    let name = lookup_name(value);
    let valid = |(at, c): (usize, char)| {
        c.is_ascii_lowercase() || c.is_ascii_digit() || at > 0 && matches!(c, '-' | '_')
    };
    match name.char_indices().all(valid) {
        true => name,
        false => String::new(),
    }
}

pub fn valid_capabilities(
    values: &BTreeMap<String, Option<bool>>,
) -> Result<BTreeMap<String, bool>, String> {
    let mut capabilities = BTreeMap::new();
    for (name, enabled) in values {
        let name = lookup_name(name);
        if !CAPABILITIES.contains(&name.as_str()) {
            return Err(format!("unsupported driver capability {}", quote(&name)));
        }
        capabilities.insert(name, enabled.unwrap_or_default());
    }
    let declares = |name: &str| capabilities.get(name).copied().unwrap_or_default();
    let unmet = |name: &&&str| declares(name) && !declares("message_delivery");
    match NEED_MESSAGE_DELIVERY.iter().find(unmet) {
        Some(name) => Err(format!(
            "driver capability {} requires message_delivery",
            quote(name)
        )),
        None => Ok(capabilities),
    }
}
