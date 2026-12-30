use attn_harness::cause;
use attn_harness::chatlog::{Failure, FailureKind};
use attn_links::bridge;
use attn_rt::receive::PartError;
use attn_session_monitor::InputError;

/// What a chat failed with, when the error is one that a chat here or on another machine gave.
pub fn carried_failure(err: &PartError) -> Option<Failure> {
    let here = || cause::<Failure>(&**err);
    let of_input = || cause::<InputError>(&**err)?.failure();
    let elsewhere = || {
        let rejected = cause::<bridge::Error>(&**err)?.call_rejected()?;
        rejected.failure.as_ref()
    };
    here().or_else(of_input).or_else(elsewhere).cloned()
}

pub const UNANSWERED_DETAILS: &str = "No answer came back, so this may not have arrived.";

/// Whether a bridge call failed after the command may have reached the outpost.
pub fn is_uncertain_bridge_error(err: &PartError) -> bool {
    cause::<bridge::Error>(&**err).is_some_and(bridge::Error::is_uncertain)
}

/// What to tell a person whose request to a chat failed. A plain refusal has no kind beyond its words.
pub fn failure_of(err: &PartError) -> Failure {
    match carried_failure(err) {
        Some(failure) => Failure {
            details: err.to_string(),
            ..failure
        },
        None if is_uncertain_bridge_error(err) => {
            Failure::new(FailureKind::Unknown, UNANSWERED_DETAILS)
        }
        None => Failure::from_error(err, FailureKind::Unknown),
    }
}
