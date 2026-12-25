use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::who::{Actor, Party};
use attn_garden::garden::events::{
    HARVESTED, LifecyclePayload, NOTE_ADDED, NoteAddedPayload, Occurrence, PARKED, REPLANTED,
    TENDED, WITHERED,
};
use attn_garden::garden::{
    COLLECTION_NOTES, COLLECTION_SEEDS, LinkedDocument, Moment, NAMESPACE, NOTE_KIND_MOVE, Note,
    Seed, Verb, WAIT_END_SEED_CLOSED, Wait, WaitEnd, closed, new_note_id, validate_note,
};
use attn_garden::inbox::Item;
use attn_protocol::go_values::STATUS_GROWING;
use attn_protocol::{SeedLinkedDocument, SeedNote, SessionID};
use attn_rt::bus::Event;
use attn_rt::docstore::{Change, Conflict, DocError, EXPECT_ABSENT, Write};
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{InboxKey, SeedChangeEffects, SeedWait, WaitEnding};

use super::error::Result;
use super::parties::Parties;
use super::seeds::Stamp;
use crate::daemon::Daemon;
use crate::pausepoints;
use crate::repositories::worktree_maintenance::ForegroundProtection;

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

pub fn note_wire(parties: &Parties, note: &Note, created_at: SystemTime) -> SeedNote {
    SeedNote {
        author: parties.actor(note.author.as_ref()),
        body: note.body.clone(),
        created_at: golang::rfc3339(created_at),
        document: note.document.as_ref().map(document_wire),
        id: note.id.clone(),
        kind: note.kind.clone(),
        seed_id: note.seed.clone(),
        seq: None,
    }
}

pub fn document_wire(document: &LinkedDocument) -> SeedLinkedDocument {
    let said = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    SeedLinkedDocument {
        kind: document.kind.clone(),
        notebook_document_id: said(&document.notebook_document_id),
        path: said(&document.path),
        repository: said(&document.repository),
        url: said(&document.url),
    }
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
                caused_by_session_id: cause.trim().into(),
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

    fn wait_ending(&self, seed: &Seed, now: SystemTime) -> Option<WaitEnding> {
        if self.wait.is_some() {
            return None;
        }
        let end = match &self.end {
            Some(end) => end.clone(),
            None if seed.status == STATUS_GROWING => {
                return Some(WaitEnding::by_new_tender(seed.tender.clone(), now));
            }
            None => WaitEnd {
                at: Moment(now),
                cause: WAIT_END_SEED_CLOSED.into(),
                detail: format!("{} {}", seed.id, seed.status),
                woke: None,
            },
        };
        Some(WaitEnding {
            end,
            unless_tender: None,
        })
    }

    fn effects(&self, seed: &Seed, now: SystemTime) -> SeedChangeEffects {
        SeedChangeEffects {
            seed_id: seed.id.clone(),
            post: self.typed.clone(),
            withdraw: self.withdrawn.clone(),
            wait: self.wait.clone().map(|wait| SeedWait {
                profile_id: seed.profile_id.clone(),
                tender: seed.tender.clone(),
                wait,
                ..SeedWait::default()
            }),
            end: self.wait_ending(seed, now),
        }
    }
}

pub fn every_note_id_taken(last: &DocError) -> String {
    format!(
        "minted {MINT_ATTEMPTS} note ids and every one was taken, which a working random source does not do: {last}"
    )
}

/// A seed as it was written, and the entries of the change.
pub struct WrittenSeed {
    pub stamp: Stamp,
    pub entries: Vec<SeedNote>,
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
        caused_by_session_id: cause.session.trim().into(),
        caused_by: actor_text(cause.by),
        directly_notified_session_id: cause.notified_session.trim().into(),
        directly_notified: notified.map(Party::to_string).unwrap_or_default(),
    };
    Ok(event.occur(seed_id, &payload)?)
}

pub fn join_detail(detail: &str, more: &str) -> String {
    match detail {
        "" => more.into(),
        detail => format!("{detail} — {more}"),
    }
}

impl Daemon {
    pub async fn announce_garden_commit(&self) {
        pausepoint::at(pausepoints::GARDEN_COMMIT_ANNOUNCING).await;
        self.announce_committed().await;
    }

    /// Keeps automatic cleanup away from worktrees while seeds change, because it reads which worktrees the seeds need.
    pub async fn protect_seed_worktrees(&self) -> ForegroundProtection {
        let maintenance = &self.repositories.maintenance;
        let ctx = CancelCtx::background();
        maintenance.protect_from_automatic_cleanup(&ctx).await
    }

    pub async fn write_seed_change(
        &self,
        seed: &Seed,
        expected: i64,
        change: &SeedChange,
    ) -> Result<WrittenSeed> {
        let protection = self.protect_seed_worktrees().await;
        self.write_seed_change_protected(&protection, seed, expected, change)
            .await
    }

    /// Writes the seed with its log and everything that the change does, in one commit.
    pub async fn write_seed_change_protected(
        &self,
        _: &ForegroundProtection,
        seed: &Seed,
        expected: i64,
        change: &SeedChange,
    ) -> Result<WrittenSeed> {
        let body = seed.encode()?;
        let mut attempt = 0;
        let (log, now, rev) = loop {
            attempt += 1;
            let log = change.log()?;
            let mut writes = vec![put(
                COLLECTION_SEEDS,
                &seed.id,
                body.clone(),
                Some(expected),
            )];
            writes.extend(log.writes.iter().cloned());
            let now = self.clock.wall();
            let effects = change.effects(seed, now);
            let commit = self
                .store
                .commit_seed_change(writes, log.events.clone(), effects, now);
            match commit.await {
                Ok((written, _)) => break (log, now, written[0].rev),
                Err(DocError::Conflict(taken)) if is_note(&taken) => {
                    if attempt == MINT_ATTEMPTS {
                        let taken = DocError::Conflict(taken);
                        return Err(every_note_id_taken(&taken).into());
                    }
                }
                Err(err) => return Err(err.into()),
            }
        };
        if closed(&seed.status) {
            self.forget_tender_resume(&seed.id);
        }
        self.announce_garden_commit().await;
        let written = Stamp {
            rev,
            created_at: now,
            updated_at: now,
        };
        let stamp = match self.read_seed(&seed.id).await {
            Ok((_, stamp)) => stamp,
            Err(_) => written,
        };
        let parties = self.parties_now().await;
        let entries = log.notes.iter().map(|note| note_wire(&parties, note, now));
        let entries = entries.collect();
        if closed(&seed.status) {
            self.post_awaited_seed_closed(seed).await;
        }
        Ok(WrittenSeed { stamp, entries })
    }
}

pub fn is_note(taken: &Conflict) -> bool {
    taken.namespace == NAMESPACE && taken.collection == COLLECTION_NOTES
}
