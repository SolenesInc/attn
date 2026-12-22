use rune::Color;

use super::MemberState;
use crate::Tokens;

/// What an agent is doing, as the daemon's sessions say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentState {
    Launching,
    Working,
    WaitingInput,
    PendingApproval,
    Scheduled,
    Idle,
    Recoverable,
    Unknown,
}

impl AgentState {
    /// The state a session's wire word names, when it names one.
    pub fn named(wire: &str) -> Option<AgentState> {
        Some(match wire {
            "launching" => AgentState::Launching,
            "working" => AgentState::Working,
            "waiting_input" => AgentState::WaitingInput,
            "pending_approval" => AgentState::PendingApproval,
            "scheduled" => AgentState::Scheduled,
            "idle" => AgentState::Idle,
            "recoverable" => AgentState::Recoverable,
            "unknown" => AgentState::Unknown,
            _ => return None,
        })
    }

    /// [`Self::named`], with a word it does not know as an unknown state.
    pub fn parse(wire: &str) -> AgentState {
        AgentState::named(wire).unwrap_or(AgentState::Unknown)
    }

    pub fn wire(self) -> &'static str {
        match self {
            AgentState::Launching => "launching",
            AgentState::Working => "working",
            AgentState::WaitingInput => "waiting_input",
            AgentState::PendingApproval => "pending_approval",
            AgentState::Scheduled => "scheduled",
            AgentState::Idle => "idle",
            AgentState::Recoverable => "recoverable",
            AgentState::Unknown => "unknown",
        }
    }

    pub fn spoken(self) -> &'static str {
        match self {
            AgentState::WaitingInput => "waiting input",
            AgentState::PendingApproval => "pending approval",
            other => other.wire(),
        }
    }

    /// The state an agent's mark is drawn in, or none for an agent that is still launching.
    pub fn ring(self) -> Option<MemberState> {
        Some(match self {
            AgentState::Launching => return None,
            AgentState::Working => MemberState::Working,
            AgentState::WaitingInput => MemberState::Waiting,
            AgentState::PendingApproval => MemberState::Approval,
            AgentState::Scheduled => MemberState::Scheduled,
            AgentState::Idle | AgentState::Recoverable => MemberState::Idle,
            AgentState::Unknown => MemberState::Unknown,
        })
    }

    /// The ink of the state's dot.
    pub fn ink(self, t: &Tokens) -> Color {
        self.ring().map_or(t.text_tertiary, |state| state.ink(t))
    }
}
