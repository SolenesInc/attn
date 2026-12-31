use std::collections::HashMap;

use attn_foundation::command::HandlerError;
use attn_garden::crew::Member;
use attn_protocol::ProfileRef;
use attn_rt::docstore::DocError;

pub const CREW_UPDATED_EVENT: &str = "crew_updated";

pub type RosterError = HandlerError;

/// The members of every profile, and the revision of each one's record by its id.
#[derive(Default)]
pub struct Roster {
    pub members: Vec<Member>,
    pub revisions: HashMap<String, i64>,
}

impl Roster {
    pub fn revision(&self, member: &Member) -> i64 {
        self.revisions.get(&member.id).copied().unwrap_or_default()
    }
}

/// Whether the roster could not be read because nothing declared it, as before the home was ever here.
pub fn undeclared(err: &RosterError) -> bool {
    let cause = err.downcast_ref::<DocError>();
    matches!(cause, Some(DocError::Undeclared { .. }))
}

/// Who asks about the crew: a session, or the profile that a client or a caller names.
#[derive(Clone, Default)]
pub struct CrewAsker {
    pub session: String,
    pub profile: ProfileRef,
}
