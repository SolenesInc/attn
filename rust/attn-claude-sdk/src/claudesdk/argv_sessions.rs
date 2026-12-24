use serde::{Deserialize, Serialize};

use super::{Error, Options};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionsState {}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SessionStore;

pub(super) fn argv_continue(o: &Options) -> Vec<String> {
    if o.continue_session.unwrap_or(false) {
        return vec!["--continue".to_string()];
    }
    Vec::new()
}

pub(super) fn argv_resume(o: &Options) -> Vec<String> {
    joined_unless_empty("--resume", o.resume.as_deref())
}

pub(super) fn argv_fork_session(o: &Options) -> Vec<String> {
    if o.fork_session.unwrap_or(false) {
        return vec!["--fork-session".to_string()];
    }
    Vec::new()
}

pub(super) fn argv_resume_session_at(o: &Options) -> Vec<String> {
    joined_unless_empty("--resume-session-at", o.resume_session_at.as_deref())
}

pub(super) fn argv_resume_drops_turn(o: &Options) -> Vec<String> {
    o.resume_drops_turn
        .iter()
        .map(|turn| format!("--resume-drops-turn={turn}"))
        .collect()
}

pub(super) fn argv_no_session_persistence(o: &Options) -> Vec<String> {
    if o.persist_session == Some(false) {
        return vec!["--no-session-persistence".to_string()];
    }
    Vec::new()
}

pub(super) fn argv_session_id(o: &Options) -> Vec<String> {
    joined_unless_empty("--session-id", o.session_id.as_deref())
}

pub(super) fn joined_unless_empty(flag: &str, value: Option<&str>) -> Vec<String> {
    match value {
        Some(value) if !value.is_empty() => vec![format!("{flag}={value}")],
        _ => Vec::new(),
    }
}

pub(super) fn refuse_sessions(_o: &Options) -> Result<(), Error> {
    Ok(())
}
