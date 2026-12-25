mod awaited;
mod chief_member;
mod chief_of_staff;
mod commands_crew;
mod crew_create;
mod crew_documents;
mod crew_home;
mod crew_paths;
mod crew_rename;
mod crew_set;
mod launch_desktops;
mod members;
mod unconverted;

use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::SessionID;
pub use awaited::NAMESPACE;
pub use crew_documents::crew_handoff_time;
pub use crew_paths::{validate_crew_handoffs_dir, validate_crew_letter_path};
pub use members::{Roster, undeclared};
use parking_lot::Mutex;

use crate::daemon::{Daemon, Features};

/// What the crew keeps in memory.
#[derive(Default)]
pub struct Crew {
    /// Held while a member starts, ends, moves or changes between a session and none, so that it is never in two.
    starts: tokio::sync::Mutex<()>,
    /// Held while automations are written, and what they need is read.
    automations: tokio::sync::Mutex<()>,
    /// Held from the read of a charter's member to the end of its write.
    charters: Arc<tokio::sync::Mutex<()>>,
    /// The session of each member that ended by itself, until its next start names it.
    exited: Mutex<HashMap<String, SessionID>>,
}

impl Daemon {
    /// Keeps automations from being written, and from starting, until the guard goes.
    pub async fn holding_automations(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.crew.automations.lock().await
    }
}

pub fn register(f: &mut Features) {
    members::register(f);
    commands_crew::register(f);
    chief_member::register(f);
    crew_documents::register(f);
    crew_rename::register(f);
    crew_set::register(f);
    launch_desktops::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
