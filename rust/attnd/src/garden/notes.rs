use std::time::SystemTime;

use attn_foundation::who::{Actor, Address};
use attn_garden::garden::events::NOTE_ADDED;
use attn_garden::garden::{
    COLLECTION_NOTES, DOCUMENT_KINDS, LinkedDocument, NAMESPACE, Note, carries_document,
    default_note_body, parse_entry_kind, parse_note_kind, validate_linked_document, validate_note,
};
use attn_protocol::go_values::{DOC_MAX_LIMIT, NOTE_KIND_HANDOFF, REFUSAL_INVALID_INPUT};
use attn_protocol::{
    SeedLinkedDocument, SeedNote, SeedNoteMessage, SeedNoteResult, SeedNotesResult, SeedSince,
    SeedSinceExpired, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::docstore::{self, Document, Filter, Query, Sort, Write};
use attn_rt::golang;
use attn_store::InboxDelivery;

use super::error::{Error, Result, failure, refuse};
use super::log::{LogEntry, MINT_ATTEMPTS, SeedChange, every_note_id_taken, note_wire};
use super::parties::Parties;
use super::read::GardenRead;
use crate::daemon::Daemon;

/// The part of the event log that a read of the garden can speak of.
#[derive(Debug, Clone, Copy)]
pub struct Bookmark {
    earliest: i64,
    pub head: i64,
}

impl Bookmark {
    pub fn expired(self, after: i64) -> bool {
        after < self.earliest - 1
    }
}

/// What `attn seed notes` asks for.
#[derive(Debug, Default)]
pub struct NotesAsked {
    pub seed_id: String,
    pub reader: SessionID,
    pub kind: Option<String>,
    pub since: Option<i64>,
    pub limit: Option<i64>,
}

/// The entry that an event of the log says was added.
#[derive(Default, serde::Deserialize)]
struct SavedNote {
    note_id: String,
}

fn equal(field: &str, value: &str) -> Filter {
    Filter {
        field: field.into(),
        op: "eq".into(),
        value: value.into(),
    }
}

fn notes_of(filters: Vec<Filter>, limit: i64) -> Query {
    Query {
        namespace: NAMESPACE.into(),
        collection: COLLECTION_NOTES.into(),
        filters,
        sort: Some(Sort {
            field: "created_at".into(),
            desc: true,
        }),
        limit,
        after: String::new(),
    }
}

fn uncounted(query: Query) -> Query {
    Query {
        sort: None,
        limit: 0,
        ..query
    }
}

pub fn linked_document(wire: &SeedLinkedDocument) -> LinkedDocument {
    let said = |text: &Option<String>| text.clone().unwrap_or_default();
    LinkedDocument {
        kind: wire.kind.clone(),
        notebook_document_id: said(&wire.notebook_document_id),
        repository: said(&wire.repository),
        path: said(&wire.path),
        url: said(&wire.url),
    }
}

fn resolve_document(
    kind: &str,
    document: Option<LinkedDocument>,
    body: &str,
) -> Result<(Option<LinkedDocument>, String)> {
    match document {
        None if !carries_document(kind) => Ok((None, body.into())),
        Some(_) if !carries_document(kind) => refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "a {kind} note carries no linked document; `{{attn seed attach}}` and `{{attn seed detach}}` are what associate a document"
            ),
        ),
        None => refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "a {kind} note needs the linked document it {kind}es; the kinds are {}",
                DOCUMENT_KINDS.join(", ")
            ),
        ),
        Some(document) => {
            let document = validate_linked_document(&document)?;
            let body = match body.trim() {
                "" => default_note_body(kind, &document),
                _ => body.into(),
            };
            Ok((Some(document), body))
        }
    }
}

pub fn of_kind(entries: Vec<SeedNote>, kind: &str) -> Vec<SeedNote> {
    let kept = entries
        .into_iter()
        .filter(|entry| kind.is_empty() || entry.kind == kind);
    kept.collect()
}

fn note_result(note: SeedNote, recipients: Vec<String>) -> SeedNoteResult {
    SeedNoteResult {
        author: note.author,
        body: note.body,
        created_at: note.created_at,
        document: note.document,
        id: note.id,
        kind: note.kind,
        ring_recipients: Some(recipients).filter(|recipients| !recipients.is_empty()),
        seed_id: note.seed_id,
        seq: note.seq,
    }
}

impl Daemon {
    pub async fn seed_note(
        &self,
        msg: &SeedNoteMessage,
        by: Option<Actor>,
    ) -> Result<SeedNoteResult> {
        self.write_asked_note(msg, by)
            .await
            .map_err(failure("note"))
    }

    async fn write_asked_note(
        &self,
        msg: &SeedNoteMessage,
        by: Option<Actor>,
    ) -> Result<SeedNoteResult> {
        let author_session = msg.source_session_id.as_deref().unwrap_or_default().trim();
        let ring = msg.ring.unwrap_or_default();
        let roles = match ring {
            true => Some(self.lock_garden_roles().await),
            false => None,
        };
        let recipients = match ring {
            true => {
                self.seed_parties(msg.seed_id.trim(), author_session)
                    .await?
            }
            false => Vec::new(),
        };
        let asked = NewNote {
            body: &msg.body,
            kind: msg.kind.as_deref().unwrap_or_default(),
            document: msg.document.as_ref().map(linked_document),
            attention_requested: ring,
            cause: author_session.into(),
        };
        let note = self.append_seed_note(&msg.seed_id, by, asked).await?;
        drop(roles);
        Ok(note_result(note, recipients))
    }

    /// Tells a seed that attn removed a worktree it was worked on in.
    pub async fn note_removed_worktree(&self, seed: &str, note: &str) -> Result<()> {
        let asked = NewNote {
            body: note,
            kind: "",
            document: None,
            attention_requested: false,
            cause: SessionID::default(),
        };
        let noted = self.append_seed_note(seed, Some(Actor::ATTN), asked);
        noted.await.map(|_| ())
    }

    pub async fn append_seed_note(
        &self,
        seed_id: &str,
        author: Option<Actor>,
        asked: NewNote<'_>,
    ) -> Result<SeedNote> {
        let kind = parse_note_kind(asked.kind)?;
        let (document, body) = resolve_document(kind, asked.document, asked.body)?;
        validate_note(&body)?;
        let (seed, _) = self.read_seed(seed_id).await?;
        let entry = LogEntry {
            note: Note {
                seed: seed.id,
                kind: kind.into(),
                body,
                author,
                document,
                ..Note::default()
            },
            attention_requested: asked.attention_requested,
            cause: asked.cause,
        };
        let commit = |write: Write, events: Vec<Event>, now: SystemTime| async move {
            let written = self
                .documents
                .commit_one_with(write, events, now, |_| Ok(false));
            written.await.map(|_| ())
        };
        let (note, at) = self.mint_and_write_note(entry, commit).await?;
        Ok(note_wire(&self.parties_now().await, &note, at))
    }

    /// Writes a note under a new id through `commit`, which may write more beside it.
    pub async fn mint_and_write_note<F: Future<Output = docstore::Result<()>>>(
        &self,
        entry: LogEntry,
        commit: impl Fn(Write, Vec<Event>, SystemTime) -> F,
    ) -> Result<(Note, SystemTime)> {
        let change = SeedChange {
            entries: vec![entry],
            ..SeedChange::default()
        };
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut log = change.log()?;
            let (Some(write), Some(note)) = (log.writes.pop(), log.notes.pop()) else {
                return Err(Error::Other("a note writes one entry".into()));
            };
            let now = self.clock.wall();
            match commit(write, log.events, now).await {
                Ok(()) => {
                    self.announce_garden_commit().await;
                    return Ok((note, now));
                }
                Err(docstore::DocError::Conflict(taken)) => {
                    if attempt == MINT_ATTEMPTS {
                        let taken = docstore::DocError::Conflict(taken);
                        return Err(every_note_id_taken(&taken).into());
                    }
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    pub async fn seed_notes_read(&self, asked: &NotesAsked) -> Result<SeedNotesResult> {
        let notes = self.seed_notes(asked).await.map_err(failure("notes"))?;
        self.consume_seed_bell(&asked.reader, &asked.seed_id).await;
        Ok(notes)
    }

    async fn seed_notes(&self, asked: &NotesAsked) -> Result<SeedNotesResult> {
        let mark = self.garden_bookmark().await?;
        let (seed, _) = self.read_seed(&asked.seed_id).await?;
        let kind = match &asked.kind {
            Some(kind) => parse_entry_kind(kind)?,
            None => "",
        };
        if let Some(after) = asked.since.filter(|after| !mark.expired(*after)) {
            let read = self.read_garden(&seed.profile_id).await?;
            let entries = self.entries_since(&read, &seed.id, after, mark).await?;
            let notes = of_kind(entries, kind);
            return Ok(SeedNotesResult {
                bookmark: mark.head,
                expired: None,
                total: notes.len() as i64,
                notes,
            });
        }
        let limit = asked
            .limit
            .filter(|limit| *limit > 0)
            .unwrap_or(DOC_MAX_LIMIT);
        let (notes, total) = self.read_notes(&seed.id, kind, limit).await?;
        Ok(SeedNotesResult {
            bookmark: mark.head,
            expired: asked.since.map(|_| self.expired_since(mark)),
            notes,
            total,
        })
    }

    fn note_from(&self, parties: &Parties, doc: &Document) -> Option<SeedNote> {
        match Note::decode(doc.body.as_bytes()) {
            Ok(note) => Some(note_wire(parties, &note, doc.created_at)),
            Err(err) => {
                self.log_unreadable_note(&doc.id, &err);
                None
            }
        }
    }

    fn log_unreadable_note(&self, id: &str, err: &str) {
        self.logf(&format!("garden: note {id} has an unreadable body: {err}"));
    }

    /// The newest entries of a seed's log, and how many there are.
    pub async fn read_notes(
        &self,
        seed_id: &str,
        kind: &str,
        limit: i64,
    ) -> Result<(Vec<SeedNote>, i64)> {
        let mut filters = vec![equal("seed", seed_id)];
        if !kind.is_empty() {
            filters.push(equal("kind", kind));
        }
        let query = notes_of(filters, limit);
        let read = self.documents.query(query.clone()).await?;
        let parties = self.parties_now().await;
        let readable = read.documents.iter();
        let notes: Vec<SeedNote> = readable
            .filter_map(|doc| self.note_from(&parties, doc))
            .collect();
        let counted = self.documents.count_query(uncounted(query)).await;
        let total = counted.map_or(notes.len() as i64, |counted| counted.count);
        Ok((notes, total))
    }

    /// Every entry of a seed's log, the newest first.
    pub async fn read_every_note(&self, seed_id: &str) -> Result<Vec<Note>> {
        let mut notes = Vec::new();
        let mut query = notes_of(vec![equal("seed", seed_id)], DOC_MAX_LIMIT);
        loop {
            let read = self.documents.query(query.clone()).await?;
            for doc in &read.documents {
                match Note::decode(doc.body.as_bytes()) {
                    Ok(note) => notes.push(note),
                    Err(err) => self.log_unreadable_note(&doc.id, &err),
                }
            }
            match read.documents.last() {
                Some(last) if read.documents.len() as i64 >= DOC_MAX_LIMIT => {
                    query.after = last.id.clone();
                }
                _ => return Ok(notes),
            }
        }
    }

    async fn freshest_handoff(&self, seed_id: &str) -> Result<Option<(SeedNote, SystemTime)>> {
        let filters = vec![equal("seed", seed_id), equal("kind", NOTE_KIND_HANDOFF)];
        let read = self.documents.query(notes_of(filters, 1)).await?;
        let Some(doc) = read.documents.first() else {
            return Ok(None);
        };
        let note = Note::decode(doc.body.as_bytes())
            .map_err(|err| format!("note {} has an unreadable body: {err}", doc.id))?;
        let wire = note_wire(&self.parties_now().await, &note, doc.created_at);
        Ok(Some((wire, doc.created_at)))
    }

    async fn handoff_or_log(&self, seed_id: &str) -> Option<(SeedNote, SystemTime)> {
        self.freshest_handoff(seed_id).await.unwrap_or_else(|err| {
            self.logf(&format!(
                "garden: reading the freshest handoff on {seed_id}: {err}"
            ));
            None
        })
    }

    pub async fn garden_handoff(&self, seed_id: &str) -> Option<SeedNote> {
        Some(self.handoff_or_log(seed_id).await?.0)
    }

    /// The newest handoff of a seed, and how many entries came after it.
    pub async fn handoff_and_newer(&self, seed_id: &str) -> (Option<SeedNote>, Option<i64>) {
        let Some((handoff, at)) = self.handoff_or_log(seed_id).await else {
            return (None, None);
        };
        let after = Filter {
            field: "created_at".into(),
            op: "gt".into(),
            value: golang::rfc3339_nano(at).into(),
        };
        let newer = notes_of(vec![equal("seed", seed_id), after], 0);
        match self.documents.count_query(uncounted(newer)).await {
            Ok(newer) => (Some(handoff), Some(newer.count)),
            Err(err) => {
                self.logf(&format!(
                    "garden: counting the entries after the handoff on {seed_id}: {err}"
                ));
                (Some(handoff), None)
            }
        }
    }

    pub async fn garden_bookmark(&self) -> Result<Bookmark> {
        let bounds = self.bus.log().bounds().await;
        let (earliest, head) = bounds.map_err(|err| format!("read the event log head: {err}"))?;
        Ok(Bookmark { earliest, head })
    }

    fn expired_since(&self, mark: Bookmark) -> SeedSinceExpired {
        SeedSinceExpired {
            earliest: mark.earliest,
            retention_seconds: self.bus.retention().as_secs() as i64,
        }
    }

    /// What a plot's logs gained since a bookmark.
    pub async fn seed_since(
        &self,
        read: &GardenRead,
        crown: &str,
        after: i64,
        mark: Bookmark,
    ) -> Result<SeedSince> {
        if mark.expired(after) {
            return Ok(SeedSince {
                after,
                entries: Vec::new(),
                expired: Some(self.expired_since(mark)),
            });
        }
        Ok(SeedSince {
            after,
            entries: self.entries_since(read, crown, after, mark).await?,
            expired: None,
        })
    }

    async fn entries_since(
        &self,
        read: &GardenRead,
        crown: &str,
        after: i64,
        mark: Bookmark,
    ) -> Result<Vec<SeedNote>> {
        let tree = read.plots().in_plot(crown);
        let subjects = tree.iter().map(|seed| seed.id.clone()).collect();
        let log = self.bus.log();
        let added = log.about(NOTE_ADDED.definition.name, subjects, after, mark.head);
        let added = added
            .await
            .map_err(|err| format!("read the entries saved after {after}: {err}"))?;
        let of = self.garden_collection(COLLECTION_NOTES).await?;
        let mut entries = Vec::with_capacity(added.len());
        let parties = self.parties_now().await;
        for event in added.iter().rev() {
            let saved: SavedNote = event
                .decode()
                .map_err(|err| format!("save {} names no entry: {err}", event.seq))?;
            let id = saved.note_id;
            let Some(doc) = self.documents.get(&of, &id).await? else {
                let lost = format!(
                    "save {} names entry {id}, which is not in the log",
                    event.seq
                );
                return Err(lost.into());
            };
            let note = Note::decode(doc.body.as_bytes())
                .map_err(|err| format!("entry {id} has an unreadable body: {err}"))?;
            entries.push(SeedNote {
                seq: Some(event.seq),
                ..note_wire(&parties, &note, doc.created_at)
            });
        }
        Ok(entries)
    }

    /// Marks what a session was told of a seed as read, because it has just read the seed.
    pub async fn consume_seed_bell(&self, session: &str, seed_id: &str) {
        let session = session.trim();
        if session.is_empty() {
            return;
        }
        let (consumed, seed_mail) = match self.read_seed_bells(session, seed_id).await {
            Ok(read) => read,
            Err(err) => {
                return self.logf(&format!(
                    "garden bell: consuming session={session} seed={seed_id}: {err}"
                ));
            }
        };
        self.end_waits_on_read_deliveries(&seed_mail).await;
        for address in &consumed {
            self.kick_inbox(address);
        }
    }

    async fn read_seed_bells(
        &self,
        session: &str,
        seed_id: &str,
    ) -> Result<(Vec<Address>, Vec<InboxDelivery>)> {
        let (mut consumed, mut seed_mail) = (Vec::new(), Vec::new());
        let roles = self.lock_garden_roles().await;
        for address in self.inbox_addresses_of(session).await? {
            self.discard_ineligible_bells(&roles, &address).await?;
            let unread = match address.as_tender_of() {
                Some(_) => {
                    self.store
                        .unread_inbox_deliveries(vec![address.clone()])
                        .await?
                }
                None => Vec::new(),
            };
            let now = self.clock.wall();
            let reader = SessionID::from(session);
            let read = self
                .store
                .read_garden_seed_inbox_items(&address, &reader, seed_id, now)
                .await?;
            if read {
                consumed.push(address);
                let of_seed = unread.into_iter().filter(|delivery| {
                    let item = &delivery.item.item;
                    item.kind == attn_garden::inbox::SEED_UPDATE && item.source == seed_id
                });
                seed_mail.extend(of_seed);
            }
        }
        Ok((consumed, seed_mail))
    }
}

/// An entry that somebody asks to add to a seed's log.
#[derive(Debug, Default)]
pub struct NewNote<'a> {
    pub body: &'a str,
    /// The empty string for a plain note.
    pub kind: &'a str,
    pub document: Option<LinkedDocument>,
    pub attention_requested: bool,
    pub cause: SessionID,
}
