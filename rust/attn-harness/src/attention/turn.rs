use std::time::SystemTime;

use attn_protocol::SessionState;

use crate::Named;
use crate::sessionstate::Reason;

pub fn opens_turn(state: &SessionState) -> bool {
    matches!(
        state,
        SessionState::WaitingInput
            | SessionState::PendingApproval
            | SessionState::Unknown
            | SessionState::Idle
    )
}

pub fn opens_turn_after_notification(state: &SessionState) -> bool {
    matches!(state, SessionState::PendingApproval | SessionState::Unknown)
}

pub fn run_failed(reason: &str) -> bool {
    let failed = [Reason::ProgramError, Reason::StopFailed];
    failed.iter().any(|failure| failure.as_str() == reason)
}

pub fn turn_by_agent(
    opened: Option<SystemTime>,
    settled: Option<SystemTime>,
    agent_at: Option<SystemTime>,
) -> bool {
    agent_at.is_some() && agent_at == opened.max(settled)
}

pub fn capture_reply_owed(
    opened: Option<SystemTime>,
    settled: Option<SystemTime>,
    capture_at: Option<SystemTime>,
) -> bool {
    opened > settled && capture_at == opened
}

pub fn breaks_snooze(state: &SessionState, reason: &str) -> bool {
    match state {
        SessionState::Unknown => true,
        SessionState::Idle => reason == Reason::ProcessExited.as_str(),
        _ => false,
    }
}

/// Whether the session never owes the user a turn: a shell has no agent.
pub fn excluded(is_shell: bool) -> bool {
    is_shell
}
