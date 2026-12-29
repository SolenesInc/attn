mod automation_provenance;
mod automation_retention;
mod automation_states;
mod automations;
mod automations_actions;
mod automations_broadcast;
mod automations_command;
mod automations_definitions;
mod automations_deliver;
mod automations_github;
mod automations_location;
mod automations_member;
mod automations_recover;
mod automations_schedule;
mod automations_seed;
mod automations_session;
mod awaited;
mod background_launch;
mod bot_commands;
mod bot_memory;
mod bot_memory_commands;
mod bot_messages;
mod bot_skill_commands;
mod bot_skills;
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
mod crew_jobs;
mod crew_paths;
mod crew_rename;
mod crew_resume;
mod crew_retire;
mod crew_set;
mod crew_start;
mod launch_desktops;
mod members;
mod onboarding;
mod prelude;
mod repos;
mod routine_cards;
mod routine_changes;
mod routine_commands;
mod routine_runs;
mod routines;
mod worker_questions;
mod workers_line;
mod ws_automations;

use std::error::Error;
use std::fmt;

use attn_foundation::command::HandlerError;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

#[methods]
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

pub fn register(f: &mut Features) {
    members::register(f);
    commands_crew::register(f);
    chief_member::register(f);
    crew_documents::register(f);
    crew_apply::register(f);
    crew_close::register(f);
    crew_handoff::register(f);
    crew_home::register(f);
    crew_rename::register(f);
    crew_retire::register(f);
    crew_set::register(f);
    crew_start::register(f);
    launch_desktops::register(f);
    automation_states::register(f);
    automation_retention::register(f);
    automations_broadcast::register(f);
    automations_deliver::register(f);
    automations_recover::register(f);
    automations_schedule::register(f);
    commands_automation::register(f);
    ws_automations::register(f);
    bot_commands::register(f);
    bot_memory_commands::register(f);
    bot_messages::register(f);
    bot_skill_commands::register(f);
    bot_skills::register(f);
    bot_turns::register(f);
    routine_commands::register(f);
    routine_runs::register(f);
    worker_questions::register(f);
    onboarding::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::crew::CrewInterfaceTable = attnd_api::provide_crew!();
