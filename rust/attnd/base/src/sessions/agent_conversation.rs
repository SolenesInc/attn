use attn_harness::harness::Move;
use attn_session_monitor::ConversationObservation;

pub fn observed(moved: Move) -> (ConversationObservation, String) {
    let observation = ConversationObservation {
        native_id: moved.conversation,
        transcript_path: moved.path.into(),
        forked: moved.forked,
    };
    (observation, moved.run)
}

/// How a session takes the conversation that its harness is in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConversationTransition {
    Move,
    /// Fails when another session of the profile is in it.
    Claim,
    /// Leaves the transcript's path as it is.
    ResumeID,
}
