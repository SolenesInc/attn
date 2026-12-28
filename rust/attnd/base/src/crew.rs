pub mod automation_provenance;
pub mod automations_actions;
pub mod awaited;
pub mod bot_commands;
pub mod bot_turns;
pub mod bots;
pub mod crew_documents;
pub mod crew_jobs;
pub mod crew_paths;
pub mod crew_set;
pub mod crew_start;
pub mod members;
pub mod routine_cards;
pub mod routine_runs;

use std::error::Error;
use std::fmt;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_garden::crew::Member;
use attn_protocol::go_values::REFUSAL_CONFLICT;

/// Go's fmt.Errorf("crew list: %w", err): what the error refuses is still found behind it.
#[derive(Debug)]
pub struct Failed {
    pub what: String,
    pub cause: HandlerError,
}

impl fmt::Display for Failed {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}: {}", self.what, self.cause)
    }
}

impl Error for Failed {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.cause)
    }
}

pub fn failed(what: &str, cause: HandlerError) -> HandlerError {
    let what = what.into();
    Failed { what, cause }.into()
}

pub fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

/// Why no start of a member can succeed until somebody changes the member.
#[derive(Debug)]
pub struct CannotStart(pub RefusedError);

impl fmt::Display for CannotStart {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(to)
    }
}

impl Error for CannotStart {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.0)
    }
}

pub fn retired_member_error(member: &Member) -> CannotStart {
    let name = &member.name;
    let refusal = format!("{name} is retired; {{attn crew restore {name}}} brings them back");
    CannotStart(RefusedError::new(REFUSAL_CONFLICT, refusal))
}
