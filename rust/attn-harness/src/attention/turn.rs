use std::time::SystemTime;

use attn_protocol::go_values::{
    STATE_IDLE, STATE_PENDING_APPROVAL, STATE_UNKNOWN, STATE_WAITING_INPUT,
};

use crate::Named;
use crate::sessionstate::Reason;

pub fn opens_turn(state: &str) -> bool {
    let open = [
        STATE_WAITING_INPUT,
        STATE_PENDING_APPROVAL,
        STATE_UNKNOWN,
        STATE_IDLE,
    ];
    open.contains(&state)
}

pub fn opens_turn_after_notification(state: &str) -> bool {
    state == STATE_PENDING_APPROVAL || state == STATE_UNKNOWN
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

pub fn breaks_snooze(state: &str, reason: &str) -> bool {
    match state {
        STATE_UNKNOWN => true,
        STATE_IDLE => reason == Reason::ProcessExited.as_str(),
        _ => false,
    }
}

/// Whether the session never owes the user a turn: a shell has no agent.
pub fn excluded(is_shell: bool) -> bool {
    is_shell
}
