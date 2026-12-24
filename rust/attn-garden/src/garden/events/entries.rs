use crate::garden::{
    NOTE_KIND_EDIT, NOTE_KIND_LINK, NOTE_KIND_MOVE, link_entry_bodies, move_entry_body,
};

use super::{Occurrence, text_of};

/// What an event writes in the logs of the seeds that it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryRule {
    /// The words for the move, before its detail.
    Move(&'static str),
    Edit,
    Link {
        linked: bool,
    },
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub seed: String,
    pub kind: &'static str,
    pub body: String,
}

impl Occurrence {
    pub fn entries(&self, detail: &str) -> Result<Vec<Entry>, String> {
        let on = |seed: &str, kind, body| Entry {
            seed: seed.into(),
            kind,
            body,
        };
        let subject = &self.subject;
        Ok(match self.event.entry {
            EntryRule::None => Vec::new(),
            EntryRule::Move(words) => match move_entry_body(words, detail.trim()) {
                body if body.is_empty() => Vec::new(),
                body => vec![on(subject, NOTE_KIND_MOVE, body)],
            },
            EntryRule::Edit => vec![on(subject, NOTE_KIND_EDIT, detail.into())],
            EntryRule::Link { linked } => {
                let edge = self.event.decode(self.payload.as_bytes())?;
                let (kind, to) = (
                    text_of(&edge, "edge_kind"),
                    text_of(&edge, "target_seed_id"),
                );
                let (on_from, on_to) = link_entry_bodies(kind, subject, to, linked);
                vec![
                    on(subject, NOTE_KIND_LINK, on_from),
                    on(to, NOTE_KIND_LINK, on_to),
                ]
            }
        })
    }
}
