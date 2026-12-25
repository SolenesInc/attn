mod automation_provenance;
mod automation_retention;
mod automation_states;
mod automations;
mod automations_actions;
mod automations_broadcast;
mod automations_definitions;
mod automations_deliver;
mod automations_github;
mod automations_location;
mod automations_member;
mod automations_recover;
mod automations_schedule;
mod automations_seed;
mod automations_session;
pub mod awaited;
mod background_launch;
mod bot_commands;
mod bot_turns;
mod bots;
mod chief_member;
mod chief_of_staff;
mod commands_automation;
mod commands_crew;
mod crew_apply;
mod crew_close;
mod crew_create;
mod crew_documents;
mod crew_handoff;
mod crew_home;
mod crew_paths;
mod crew_rename;
mod crew_resume;
mod crew_retire;
mod crew_set;
mod crew_start;
mod launch_desktops;
pub mod members;
mod onboarding;
mod repos;
mod routine_cards;
mod routine_changes;
mod routine_commands;
mod routine_runs;
mod routines;
mod ws_automations;

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use attn_asks::automation::DeliveryResult;
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_garden::crew::Member;
use attn_protocol::SessionID;
use attn_protocol::go_values::REFUSAL_CONFLICT;
use attn_rt::keyed::KeyedLocks;
pub use automation_provenance::automation_provenance;
pub use awaited::NAMESPACE;
pub use bot_commands::BOTS_UPDATED;
pub use bot_turns::BotSaid;
pub use bots::{CHAT_LOG_CLOSED, versions_wire};
pub use crew_documents::crew_handoff_time;
pub use crew_paths::{validate_crew_handoffs_dir, validate_crew_letter_path};
pub use crew_start::CrewStartRequest;
pub use members::{CrewAsker, Roster, undeclared};
use parking_lot::Mutex;

use crate::daemon::{Daemon, Features};

/// What the crew keeps in memory.
#[derive(Default)]
pub struct Crew {
    /// Held while a member starts, ends, moves or changes between a session and none, so that it is never in two.
    starts: tokio::sync::Mutex<()>,
    /// Held while automations are written, and what they need is read.
    automations: tokio::sync::Mutex<()>,
    /// What each run started, from its agent's first turn until the run is saved as delivered.
    launched: Mutex<HashMap<String, DeliveryResult>>,
    /// The runs whose agents have still to take their first turn.
    confirming: Mutex<HashSet<String>>,
    /// Held while attn's own clone of a repository is made or fetched into, by the repository's identity.
    repository_stores: KeyedLocks<String>,
    /// Held from the read of a charter's member to the end of its write.
    charters: Arc<tokio::sync::Mutex<()>>,
    /// Held while the results of routines are handed to their bots, so that none is handed twice.
    handoffs: tokio::sync::Mutex<routine_runs::RoutineHandoffs>,
    /// The session of each member that ended by itself, until its next start names it.
    exited: Mutex<HashMap<String, SessionID>>,
}

impl Daemon {
    /// Holds off every start, end and move of a crew member.
    pub async fn holding_crew_starts(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.crew.starts.lock().await
    }

    /// Keeps automations from being written, and from starting, until the guard goes.
    pub async fn holding_automations(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.crew.automations.lock().await
    }
}

/// Go's fmt.Errorf("crew list: %w", err): what the error refuses is still found behind it.
#[derive(Debug)]
struct Failed {
    what: String,
    cause: HandlerError,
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

/// Go's errors.Join: each failure on its line, and what the first one refuses is found behind it.
fn joined(failures: Vec<HandlerError>) -> Result<(), HandlerError> {
    let mut failures = failures.into_iter();
    let Some(first) = failures.next() else {
        return Ok(());
    };
    let others: Vec<String> = failures.map(|failure| failure.to_string()).collect();
    if others.is_empty() {
        return Err(first);
    }
    Err(Joined { first, others }.into())
}

#[derive(Debug)]
struct Joined {
    first: HandlerError,
    others: Vec<String>,
}

impl fmt::Display for Joined {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}\n{}", self.first, self.others.join("\n"))
    }
}

impl Error for Joined {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.first)
    }
}

fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

/// Why no start of a member can succeed until somebody changes the member.
#[derive(Debug)]
pub struct CannotStart(RefusedError);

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

fn retired_member_error(member: &Member) -> CannotStart {
    let name = &member.name;
    let refusal = format!("{name} is retired; {{attn crew restore {name}}} brings them back");
    CannotStart(RefusedError::new(REFUSAL_CONFLICT, refusal))
}

pub fn register(f: &mut Features) {
    members::register(f);
    commands_crew::register(f);
    chief_member::register(f);
    crew_documents::register(f);
    crew_apply::register(f);
    crew_close::register(f);
    crew_handoff::register(f);
    crew_rename::register(f);
    crew_retire::register(f);
    crew_set::register(f);
    crew_start::register(f);
    launch_desktops::register(f);
    automation_states::register(f);
    automation_retention::register(f);
    automations_broadcast::register(f);
    automations_recover::register(f);
    automations_schedule::register(f);
    commands_automation::register(f);
    ws_automations::register(f);
    bot_commands::register(f);
    bot_turns::register(f);
    routine_commands::register(f);
    routine_runs::register(f);
    onboarding::register(f);
}
