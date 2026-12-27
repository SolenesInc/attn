use attn_foundation::sessionref;
use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{Note, check_note_headline};
use attn_protocol::{SeedCheckRollupEntry, SeedSharedCheck};

use crate::prelude::*;
use attnd_base::garden::read::GardenRead;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// What the bell says of a check's entry.
    pub async fn check_note_inbox_text(&self, note: &Note) -> String {
        let party = note.author.as_ref().and_then(Actor::party);
        let by = match party.as_ref().and_then(Party::as_session) {
            Some(session) => sessionref::short(session).into_owned(),
            None => self.actor_name(note.author.as_ref()).await,
        };
        format!("check {} by {by}", check_note_headline(&note.body))
    }
}

#[methods]
impl GardenRead {
    pub fn shared_checks(&self, id: &str) -> Option<Vec<SeedSharedCheck>> {
        let rollups = self.plots().shared_check_rollups(id).into_iter();
        let wire = rollups.map(|rollup| SeedSharedCheck {
            id: rollup.check.id,
            text: rollup.check.text,
            removed: rollup.check.removed,
            seeds: rollup
                .seeds
                .into_iter()
                .map(|entry| SeedCheckRollupEntry {
                    seed_id: entry.seed_id,
                    state: entry.state.as_str().into(),
                    has_report: entry.has_report,
                })
                .collect(),
        });
        Some(wire.collect::<Vec<_>>()).filter(|checks| !checks.is_empty())
    }
}
