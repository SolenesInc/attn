use std::collections::HashMap;

use attn_foundation::who::{Actor, Party};
use attn_garden::garden::events::{
    HARVESTED, LifecyclePayload, NOTE_ADDED, NoteAddedPayload, Occurrence, PARKED, REPLANTED,
    TENDED, WITHERED,
};
use attn_garden::garden::{
    COLLECTION_NOTES, NAMESPACE, NOTE_KIND_MOVE, Note, Verb, Wait, WaitEnd, new_note_id,
    validate_note,
};
use attn_garden::inbox::Item;
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::docstore::{Change, DocError, EXPECT_ABSENT, Write};
use attn_store::InboxKey;

use crate::garden::error::Result;

pub const MINT_ATTEMPTS: usize = 3;

/// What the stored events of the garden name as their source.
const EVENT_SOURCE: &str = "garden";

/// An event about a seed, with the words that its log entry adds.
#[derive(Debug, Clone)]
pub struct SeedEvent {
    pub occurrence: Occurrence,
    pub detail: String,
}

impl From<Occurrence> for SeedEvent {
    fn from(occurrence: Occurrence) -> SeedEvent {
        SeedEvent {
            occurrence,
            detail: String::new(),
        }
    }
}

/// An entry of a seed's log. The note's id is empty until it is written.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub note: Note,
    pub attention_requested: bool,
    pub cause: SessionID,
}

/// What happens to seeds in one commit.
#[derive(Clone, Default)]
pub struct SeedChange {
    pub author: Option<Actor>,
    pub cause: SessionID,
    /// The seeds that this change plants. Their logs start empty.
    pub born: Vec<String>,
    pub events: Vec<SeedEvent>,
    pub entries: Vec<LogEntry>,
    pub typed: Option<Item>,
    pub withdrawn: Option<InboxKey>,
    pub wait: Option<Wait>,
    pub end: Option<WaitEnd>,
}

pub struct SeedChangeLog {
    pub writes: Vec<Write>,
    pub events: Vec<Event>,
    pub notes: Vec<Note>,
}

pub fn put(collection: &str, id: &str, body: String, expected: Option<i64>) -> Write {
    Write {
        namespace: NAMESPACE.into(),
        collection: collection.into(),
        id: id.into(),
        change: Change::Put(body),
        expected,
    }
}

pub fn actor_text(actor: Option<&Actor>) -> String {
    actor.map(Actor::to_string).unwrap_or_default()
}

impl SeedChange {
    /// The entries that were asked for, then one for each event that writes one. The moves of one seed share an entry.
    fn all_entries(&self) -> Result<Vec<LogEntry>> {
        let mut entries = self.entries.clone();
        let mut move_on: HashMap<String, usize> = HashMap::new();
        for event in &self.events {
            for rendered in event.occurrence.entries(&event.detail)? {
                if self.born.contains(&rendered.seed) {
                    continue;
                }
                if rendered.kind == NOTE_KIND_MOVE {
                    if let Some(at) = move_on.get(&rendered.seed) {
                        let body = &mut entries[*at].note.body;
                        body.push_str("; ");
                        body.push_str(&rendered.body);
                        continue;
                    }
                    move_on.insert(rendered.seed.clone(), entries.len());
                }
                entries.push(LogEntry {
                    note: Note {
                        seed: rendered.seed,
                        kind: rendered.kind.into(),
                        body: rendered.body,
                        author: self.author.clone(),
                        ..Note::default()
                    },
                    attention_requested: false,
                    cause: self.cause.clone(),
                });
            }
        }
        Ok(entries)
    }

    pub fn log(&self) -> Result<SeedChangeLog> {
        let entries = self.all_entries()?;
        let mut occurrences: Vec<Occurrence> = self.occurrences().cloned().collect();
        let mut writes = Vec::with_capacity(entries.len());
        let mut notes = Vec::with_capacity(entries.len());
        for LogEntry {
            mut note,
            attention_requested,
            cause,
        } in entries
        {
            validate_note(&note.body)?;
            if note.id.is_empty() {
                note.id = new_note_id();
            }
            let body = note.encode()?;
            writes.push(put(COLLECTION_NOTES, &note.id, body, Some(EXPECT_ABSENT)));
            let added = NoteAddedPayload {
                note_id: note.id.clone(),
                attention_requested,
                caused_by_session_id: SessionID::new(cause.as_str().trim()),
                caused_by: actor_text(note.author.as_ref()),
            };
            occurrences.push(NOTE_ADDED.occur(&note.seed, &added)?);
            notes.push(note);
        }
        let events = occurrences.into_iter().map(|occurrence| Event {
            name: occurrence.event.name.into(),
            subject: occurrence.subject,
            payload: occurrence.payload,
            source: EVENT_SOURCE.into(),
            ..Event::default()
        });
        Ok(SeedChangeLog {
            events: events.collect(),
            writes,
            notes,
        })
    }

    pub fn occurrences(&self) -> impl Iterator<Item = &Occurrence> {
        self.events.iter().map(|event| &event.occurrence)
    }
}

pub fn every_note_id_taken(last: &DocError) -> String {
    format!(
        "minted {MINT_ATTEMPTS} note ids and every one was taken, which a working random source does not do: {last}"
    )
}

pub struct SeedCause<'a> {
    pub session: SessionID,
    pub by: Option<&'a Actor>,
    pub notified_session: SessionID,
    pub directly_notified: Option<Party>,
}

pub fn lifecycle_occurrence(
    verb: Verb,
    seed_id: &str,
    attention_requested: bool,
    cause: SeedCause,
) -> Result<Occurrence> {
    let event = match verb {
        Verb::Tend => TENDED,
        Verb::Park => PARKED,
        Verb::Harvest => HARVESTED,
        Verb::Wither => WITHERED,
        Verb::Replant => REPLANTED,
    };
    let notified = cause.directly_notified.as_ref();
    let payload = LifecyclePayload {
        attention_requested,
        caused_by_session_id: SessionID::new(cause.session.as_str().trim()),
        caused_by: actor_text(cause.by),
        directly_notified_session_id: SessionID::new(cause.notified_session.as_str().trim()),
        directly_notified: notified.map(Party::to_string).unwrap_or_default(),
    };
    Ok(event.occur(seed_id, &payload)?)
}
