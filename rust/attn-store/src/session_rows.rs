use std::collections::HashMap;

use attn_protocol::{Session, SessionID};
use parking_lot::{Mutex, MutexGuard};

use crate::store_sessions::AgentDriverReportCursor;

/// The sessions that were read since the last write to one of their tables. Who asks holds the store's lock and names the
/// count of those writes (`Writes::sessions`), and another count than the last one empties it.
#[derive(Default)]
pub(crate) struct SessionRows(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    generation: u64,
    /// None for a session that is not open, and whether the row is a copy.
    sessions: HashMap<SessionID, (Option<Session>, bool)>,
    drivers: HashMap<SessionID, AgentDriverReportCursor>,
}

impl SessionRows {
    fn at(&self, generation: u64) -> MutexGuard<'_, Kept> {
        let mut kept = self.0.lock();
        if kept.generation != generation {
            *kept = Kept {
                generation,
                ..Kept::default()
            };
        }
        kept
    }

    pub fn session(&self, id: &str, generation: u64) -> Option<(Option<Session>, bool)> {
        self.at(generation).sessions.get(id).cloned()
    }

    pub fn keep_session(&self, id: &str, generation: u64, row: Option<Session>, copied: bool) {
        self.at(generation)
            .sessions
            .insert(SessionID::new(id), (row, copied));
    }

    pub fn driver(&self, id: &str, generation: u64) -> Option<AgentDriverReportCursor> {
        self.at(generation).drivers.get(id).cloned()
    }

    pub fn keep_driver(&self, id: &str, generation: u64, cursor: AgentDriverReportCursor) {
        self.at(generation)
            .drivers
            .insert(SessionID::new(id), cursor);
    }
}
