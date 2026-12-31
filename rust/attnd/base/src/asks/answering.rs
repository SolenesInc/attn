use std::fmt;

use attn_foundation::command::{CommandError, RefusalCode};
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;

use crate::asks::ASK_GONE;

/// The client that answers an ask, in its own name unless it passes on what the user said.
#[derive(Clone, Copy)]
pub struct Answerer<'a> {
    pub actor: &'a Actor,
    pub as_user: bool,
}

/// Why an answer was not taken.
#[derive(Debug)]
pub enum AnswerError {
    /// The ask is answered or withdrawn, or no ask of the profile.
    Gone,
    /// The answer does not fit the ask's questions.
    Invalid(String),
    Failed(CommandError),
}

impl fmt::Display for AnswerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnswerError::Gone => f.write_str(ASK_GONE),
            AnswerError::Invalid(why) => f.write_str(why),
            AnswerError::Failed(err) => err.fmt(f),
        }
    }
}

impl From<CommandError> for AnswerError {
    fn from(err: CommandError) -> AnswerError {
        AnswerError::Failed(err)
    }
}

impl From<RefusedError> for AnswerError {
    fn from(err: RefusedError) -> AnswerError {
        AnswerError::Failed(err.into())
    }
}

impl From<AnswerError> for CommandError {
    fn from(err: AnswerError) -> CommandError {
        match err {
            AnswerError::Gone => CommandError::refuse(RefusalCode::AskNotOpen, ASK_GONE),
            AnswerError::Invalid(why) => CommandError::usage(why),
            AnswerError::Failed(err) => err,
        }
    }
}
