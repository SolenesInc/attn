//! One chat in its session: where each part of it is stored, and what is kept in memory to find it.
//!
//! What is one for the chat, and each row that can still change, is a document. A row of the timeline becomes an entry when its
//! run has ended. An entry never changes, so a later change to the row is a new entry with the row's id, and the newest counts.

mod given_up;
mod old;
mod reads;
mod rows;
mod tree;
mod writer;

pub use given_up::{STOP_UNSENT, given_back, given_up_end, handed, starts_over, stays, unswitched};
pub(super) use old::Old;
pub use rows::{Row as KeptRow, Rows as KeptRows};

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use attn_rt::gojson::is_default;
use attn_rt::golang::quote;
use attnx_kernel::{
    ConversationId, Document, DocumentAddress, DocumentQuery, EntryId, EntryQuery, History,
    LatestFork, NewEntry, NewSubmission, Place, Point, ROOT_CONVERSATION, ScanOrder, Scope,
    Session, SessionError, SubmissionId, Tx, delta,
};
use serde::{Deserialize, Serialize};

use super::go_back::SessionRef;
use super::requests::NO_ENTRY;
use super::{
    Applied, ApprovalChoice, Data, Head, Input, InputState, Kind, Result, StoredRequest, Wait,
    conflict,
};
use crate::Named;
use crate::harness::{self, BotTold};
use tree::{Fork, Line, Said, Tree};

/// Changes of a document until it is stored whole again. An answer of 10,000 lines wrote 653 MB with 16, 298 with 64, 207 with
/// 256 and 228 with 1,024 (oma, 2026-12-28).
const WHOLE_AFTER: usize = 256;

/// `chat.mapper` replaces an opaque ~85 KB JSON string wholesale on each tool round; keeping 256 deltas bloated real sessions to
/// 15-22 MB and added 17-100+ ms to cold opens (oma, 2026-12-30).
const MAPPER_WHOLE_AFTER: usize = 0;

macro_rules! whole_after_or_default {
    () => {
        WHOLE_AFTER
    };
    ($whole:expr) => {
        $whole
    };
}

macro_rules! documents {
    ($($(#[$meta:meta])* $name:ident($value:ty) = $kind:literal, $of:ty, $key:expr $(, $whole:expr)?;)*) => {$(
        $(#[$meta])*
        #[derive(Default, Serialize, Deserialize)]
        struct $name {
            kept: $value,
        }

        impl Document for $name {
            const KIND: &'static str = $kind;
            const VERSION: u32 = 1;
            type Of = $of;

            fn place(of: $of) -> Place {
                let history = History::Latest(LatestFork::Initial);
                let place = Place::conversation(ROOT_CONVERSATION, history);
                let key: fn($of) -> Option<String> = $key;
                match key(of) {
                    Some(key) => place.member(key),
                    None => place,
                }
            }

            fn checkpoint(&self, _: &[delta::Op], changes_since_whole: usize) -> bool {
                changes_since_whole >= whole_after_or_default!($($whole)?)
            }
        }
    )*};
}

documents! {
    HeadDoc(Head) = "chat.head", (), |()| None;
    /// What the mapper keeps, as the text that it gave.
    StateDoc(String) = "chat.mapper", (), |()| None, MAPPER_WHOLE_AFTER;
    OutboxDoc(BTreeMap<i64, String>) = "chat.outbox", (), |()| None;
    WaitsDoc(BTreeMap<i64, Wait>) = "chat.waits", (), |()| None;
    HoldsDoc(Vec<Held>) = "chat.holds", (), |()| None;
    ParkedDoc(BTreeMap<harness::ID, Parked>) = "chat.parked", (), |()| None;
    TreeDoc(Tree) = "chat.tree", (), |()| None;
    /// By the id of the row that it marks.
    MarkDoc(Mark) = "chat.mark", String, Some;
    /// A row of the timeline that is no entry yet, by its id.
    RowDoc(Row) = "chat.row", String, Some;
    InputDoc(InputRow) = "chat.input", String, Some;
    RequestDoc(StoredRequest) = "chat.request", String, Some;
}

/// One entry of the chat, as it is stored.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Row {
    seq: i64,
    id: String,
    kind: String,
    changed: i64,
    /// The lines that a call added and removed.
    #[serde(default, skip_serializing_if = "is_default")]
    lines: (i64, i64),
    data: String,
    /// The text of the data that grows. It is apart from the rest so that only what it grew by is stored.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    text: String,
}

impl Row {
    fn holds(&mut self, mut data: Data) -> Result<()> {
        self.kind = data.kind().to_string();
        self.lines = lines_of(&data);
        self.text = data.grows().map(std::mem::take).unwrap_or_default();
        self.data = data.text()?;
        Ok(())
    }

    /// The form that a row has when nothing of its run changes any more.
    fn entry(&self) -> Result<NewEntry, SessionError> {
        let data = serde_json::to_value(self);
        let data = data
            .map_err(|err| SessionError::Rejected(format!("entry {}: {err}", quote(&self.id))))?;
        Ok(NewEntry {
            kind: format!("chat.{}", self.kind),
            data: Some(data),
            ..NewEntry::default()
        })
    }

    fn data(&self) -> Result<Data> {
        let read = Data::decode(&self.kind, self.data.as_bytes());
        let mut data = read.map_err(|err| format!("entry {}: {err}", quote(&self.id)))?;
        data.append(&self.text);
        Ok(data)
    }
}

fn lines_of(data: &Data) -> (i64, i64) {
    match data {
        Data::Call(call) => {
            let diff = call.diff.as_ref();
            diff.map_or((0, 0), |diff| (diff.added, diff.removed))
        }
        _ => (0, 0),
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct InputRow {
    seq: i64,
    input: Input,
    /// The input whose prompt carried it to the agent, when that is another.
    prompt: String,
    ring_settled: bool,
    /// No agent read it, and the person does not have its words back yet.
    #[serde(default)]
    owes_words: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    compact_open: bool,
    bot_routines: Option<i64>,
    bot_skills: Option<i64>,
    bot_memory: Option<i64>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Held {
    call: String,
    request: String,
    choice: ApprovalChoice,
    words: String,
    /// The JSON of a rule, or empty.
    rule: String,
}

/// The session of a harness that does not hold the chat now.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Parked {
    session: String,
    config: String,
    seen: i64,
    applied: Applied,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Mark {
    harness: harness::ID,
    place: SessionRef,
    applied: Applied,
}

/// What is small enough to copy for each change.
#[derive(Clone, Default, PartialEq)]
struct Small {
    head: Head,
    state: Option<String>,
    outbox: BTreeMap<i64, String>,
    waits: BTreeMap<i64, Wait>,
    holds: Vec<Held>,
    parked: BTreeMap<harness::ID, Parked>,
    tree: Rc<Tree>,
}

impl Small {
    async fn read(session: &Session) -> Result<Small> {
        macro_rules! kept {
            ($doc:ident) => {
                session.snapshot::<$doc>(()).await?.unwrap_or_default().kept
            };
        }
        Ok(Small {
            head: kept!(HeadDoc),
            state: None,
            outbox: kept!(OutboxDoc),
            waits: kept!(WaitsDoc),
            holds: kept!(HoldsDoc),
            parked: kept!(ParkedDoc),
            tree: Rc::new(kept!(TreeDoc)),
        })
    }

    fn agent_sessions(&self) -> BTreeSet<String> {
        let parked = self.parked.values();
        let sessions = parked.map(|parked| &parked.session);
        let sessions = sessions.chain(self.tree.agent_sessions());
        let sessions = sessions.chain([&self.head.agent_session]);
        sessions.filter(|id| !id.is_empty()).cloned().collect()
    }
}

/// Where the newest form of a row is.
#[derive(Clone, Copy, PartialEq)]
enum Stored {
    Nowhere,
    Document,
    Entry(EntryId),
}

#[derive(Clone)]
struct Placed {
    id: Rc<str>,
    kind: Kind,
    changed: i64,
    conversation: ConversationId,
    stored: Stored,
    /// Its oldest form that is an entry, from which on a fork shows it.
    shown_from: Option<EntryId>,
    lines: (i64, i64),
    /// Of a message of the user, unless it went back to them.
    said: Option<Rc<Said>>,
}

impl Placed {
    fn went_back(&self) -> bool {
        self.kind == Kind::User && self.said.is_none()
    }
}

/// Every row by its place, by its id and by its last change.
#[derive(Default)]
struct Timeline {
    rows: BTreeMap<i64, Placed>,
    places: BTreeMap<Rc<str>, i64>,
    changes: BTreeSet<(i64, i64)>,
    /// The rows that are in documents.
    open: BTreeSet<Rc<str>>,
    before: Vec<(Rc<str>, Option<(i64, Placed)>)>,
    /// The place that each place of the chat follows, 0 for the start.
    after: BTreeMap<i64, i64>,
    /// The other way around, the oldest first.
    next: BTreeMap<i64, Vec<i64>>,
    /// The places whose messages went back to the person in the change that runs, with what each followed.
    gone: Vec<(i64, i64)>,
}

impl Timeline {
    fn at(&self, id: &str) -> Option<(i64, &Placed)> {
        let seq = *self.places.get(id)?;
        Some((seq, &self.rows[&seq]))
    }

    fn insert(&mut self, seq: i64, placed: Placed) {
        self.places.insert(placed.id.clone(), seq);
        self.changes.insert((placed.changed, seq));
        if placed.stored == Stored::Document {
            self.open.insert(placed.id.clone());
        }
        self.rows.insert(seq, placed);
    }

    fn take(&mut self, id: &str) -> Option<(i64, Placed)> {
        let seq = self.places.remove(id)?;
        let placed = self.rows.remove(&seq)?;
        self.changes.remove(&(placed.changed, seq));
        self.open.remove(id);
        Some((seq, placed))
    }

    /// Puts a row in place of the one with its id, until the change is undone.
    fn put(&mut self, seq: i64, placed: Placed) {
        let id = placed.id.clone();
        let before = self.take(&id);
        self.before.push((id, before));
        self.insert(seq, placed);
    }

    fn undo(&mut self) {
        while let Some((place, after)) = self.gone.pop() {
            self.begin_place(place, after);
        }
        while let Some((id, before)) = self.before.pop() {
            let taken = self.take(&id);
            match (before, taken) {
                (Some((seq, placed)), _) => self.insert(seq, placed),
                (None, Some((seq, _))) => self.forget_place(seq),
                (None, None) => {}
            }
        }
    }

    fn last_seq(&self) -> i64 {
        self.rows.last_key_value().map_or(0, |(seq, _)| *seq)
    }

    /// The rows of a branch before that one, the newest first.
    fn before(&self, line: &Line, before: i64) -> impl Iterator<Item = (i64, &Placed)> {
        let rows = self.rows.range(..before).rev();
        let rows = rows.map(|(seq, placed)| (*seq, placed));
        rows.filter(move |(seq, placed)| line.shows(*seq, placed))
    }

    /// The rows of a branch after that one, the oldest first.
    fn after(&self, line: &Line, after: i64) -> impl Iterator<Item = (i64, &Placed)> {
        let rows = self.rows.range(after.saturating_add(1)..);
        let rows = rows.map(|(seq, placed)| (*seq, placed));
        rows.filter(move |(seq, placed)| line.shows(*seq, placed))
    }

    fn last_end(&self, line: &Line, before: i64) -> i64 {
        let mut rows = self.before(line, before);
        let end = rows.find(|(_, placed)| placed.kind == Kind::End);
        end.map_or(0, |(seq, _)| seq)
    }

    /// What the run open at that place has so far, the oldest first.
    fn run(&self, line: &Line, before: i64) -> Vec<(i64, &Placed)> {
        let rows = self.before(line, before);
        let mut run: Vec<_> = rows
            .take_while(|(_, placed)| placed.kind != Kind::End)
            .collect();
        run.reverse();
        run
    }

    fn run_start(&self, line: &Line, before: i64) -> Option<(i64, &Placed)> {
        let run = self.run(line, before).into_iter();
        run.into_iter()
            .find(|(_, placed)| super::RUN_KINDS.contains(&placed.kind))
    }
}

/// A map that can take back what changed since it was last settled.
struct Undoable<V> {
    now: BTreeMap<String, V>,
    before: BTreeMap<String, Option<V>>,
}

impl<V> Default for Undoable<V> {
    fn default() -> Self {
        Undoable {
            now: BTreeMap::new(),
            before: BTreeMap::new(),
        }
    }
}

impl<V> Undoable<V> {
    fn set(&mut self, key: &str, value: Option<V>) {
        let before = match value {
            Some(value) => self.now.insert(key.into(), value),
            None => self.now.remove(key),
        };
        self.before.entry(key.into()).or_insert(before);
    }

    fn undo(&mut self) {
        for (key, before) in std::mem::take(&mut self.before) {
            match before {
                Some(value) => self.now.insert(key, value),
                None => self.now.remove(&key),
            };
        }
    }
}

/// What finds an input without reading it.
#[derive(Clone)]
struct InputPlace {
    seq: i64,
    state: InputState,
    prompt: String,
    compact_open: bool,
    goes_back: bool,
    comes_back: bool,
    owes_ring: bool,
    owes_words: bool,
    bot_told: BotTold,
}

impl InputPlace {
    fn of(row: &InputRow) -> InputPlace {
        InputPlace {
            seq: row.seq,
            state: row.input.state.clone(),
            prompt: row.prompt.clone(),
            compact_open: row.compact_open,
            goes_back: row.input.go_back.is_some(),
            comes_back: row.input.comes_back,
            owes_ring: row.input.ring.is_some() && !row.ring_settled,
            owes_words: row.owes_words,
            bot_told: BotTold {
                instructions: row.input.bot_instructions,
                routine_changes: row.bot_routines,
                skills: row.bot_skills,
                memory: row.bot_memory,
            },
        }
    }
}

/// What stores a change: the session, in a commit of its own, or a task of it, in the commit that moves the task on.
pub(super) trait Commits {
    /// The change is part of a commit that has begun. The kernel's memory of documents can wait for that commit to end, so
    /// only storage answers a read.
    const IN_A_COMMIT: bool = false;

    async fn store<T>(
        self,
        change: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, SessionError>,
    ) -> Result<T, SessionError>;
}

impl Commits for Session {
    async fn store<T>(
        self,
        change: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        self.commit(change).await
    }
}

pub(super) struct Kept {
    chat: String,
    session: Session,
    small: Small,
    timeline: Timeline,
    marks: Undoable<Mark>,
    inputs: Undoable<InputPlace>,
    requests: Undoable<StoredRequest>,
    /// What the change that runs gave rows and inputs.
    new_data: BTreeMap<String, Data>,
    new_inputs: BTreeMap<String, InputRow>,
    admit_request: Option<StoredRequest>,
    settle_requests: Vec<StoredRequest>,
    /// The branch that the change makes live, until the kernel gives it a name.
    new_branch: Option<Fork>,
    /// The change leaves the live branch, so that no row of it stays open.
    leaves: bool,
    in_a_commit: bool,
}

// pi-durable reads as many at a time.
const PAGE: usize = 256;

impl Kept {
    pub(super) async fn load(chat: &str, session: Session) -> Result<Kept> {
        let small = Small::read(&session).await?;
        let mut timeline = Timeline::default();
        let placed = |row: &Row, conversation, stored| -> Result<Placed> {
            let kind = Kind::read(&row.kind)
                .ok_or_else(|| format!("unknown entry kind {}", quote(&row.kind)))?;
            Ok(Placed {
                id: row.id.as_str().into(),
                kind,
                changed: row.changed,
                conversation,
                stored,
                shown_from: match stored {
                    Stored::Entry(entry) => Some(entry),
                    _ => None,
                },
                lines: row.lines,
                said: match kind {
                    Kind::User => Said::of(&row.data()?),
                    _ => None,
                },
            })
        };
        let mut place = |seq, mut placed: Placed| {
            let older = timeline.take(&placed.id);
            let older = older.and_then(|(_, older)| older.shown_from);
            placed.shown_from = older.or(placed.shown_from);
            timeline.insert(seq, placed);
        };
        for conversation in small.tree.branches.keys().copied() {
            let query = EntryQuery {
                conversation,
                oldest: None,
                newest: None,
                order: Some(ScanOrder::Descending),
            };
            let (mut own, mut cursor) = (Vec::new(), None);
            'reading: loop {
                let page = session.read(|records| records.scan_entries(query, PAGE, cursor));
                let page = page.await?;
                for entry in page.items {
                    if entry.conversation_id != conversation {
                        break 'reading;
                    }
                    let row: Row = serde_json::from_value(entry.data.unwrap_or_default())?;
                    own.push((
                        row.seq,
                        placed(&row, conversation, Stored::Entry(entry.id))?,
                    ));
                }
                cursor = page.next;
                if cursor.is_none() {
                    break;
                }
            }
            for (seq, placed) in own.into_iter().rev() {
                place(seq, placed);
            }
        }
        let live = small.tree.live;
        each::<RowDoc>(&session, |_, RowDoc { kept: row }| {
            place(row.seq, placed(&row, live, Stored::Document)?);
            Ok(())
        })
        .await?;
        timeline.find_places(&small.tree);
        let mut marks = BTreeMap::new();
        each::<MarkDoc>(&session, |id, MarkDoc { kept: mark }| {
            marks.insert(id, mark);
            Ok(())
        })
        .await?;
        let mut inputs = BTreeMap::new();
        each::<InputDoc>(&session, |id, InputDoc { kept: row }| {
            inputs.insert(id, InputPlace::of(&row));
            Ok(())
        })
        .await?;
        let mut requests = BTreeMap::new();
        each::<RequestDoc>(&session, |id, RequestDoc { kept: req }| {
            requests.insert(id, req);
            Ok(())
        })
        .await?;
        Ok(Kept {
            chat: chat.into(),
            session,
            small,
            timeline,
            marks: Undoable {
                now: marks,
                before: BTreeMap::new(),
            },
            inputs: Undoable {
                now: inputs,
                before: BTreeMap::new(),
            },
            requests: Undoable {
                now: requests,
                before: BTreeMap::new(),
            },
            new_data: BTreeMap::new(),
            new_inputs: BTreeMap::new(),
            admit_request: None,
            settle_requests: Vec::new(),
            new_branch: None,
            leaves: false,
            in_a_commit: false,
        })
    }

    /// Runs the rules, which say whether they changed anything, and stores what they did in one commit. Gives the new
    /// position with it. After an error nothing has changed.
    pub(super) async fn change<T>(
        &mut self,
        rules: impl AsyncFnOnce(&mut Kept) -> Result<(T, bool)>,
    ) -> Result<(T, Option<i64>)> {
        let session = self.session.clone();
        self.change_in(session, rules).await
    }

    /// The same, in a commit that does more than this change.
    pub(super) async fn change_in<T, C: Commits>(
        &mut self,
        commits: C,
        rules: impl AsyncFnOnce(&mut Kept) -> Result<(T, bool)>,
    ) -> Result<(T, Option<i64>)> {
        let small = self.small.clone();
        self.in_a_commit = C::IN_A_COMMIT;
        let done = match rules(self).await {
            Ok((value, true)) => {
                let stored = self.store(&small, commits).await;
                stored.map(|()| (value, Some(self.small.head.position)))
            }
            Ok((value, false)) => Ok((value, None)),
            Err(err) => Err(err),
        };
        if !matches!(done, Ok((_, Some(_)))) {
            self.small = small;
            self.timeline.undo();
            self.marks.undo();
            self.inputs.undo();
            self.requests.undo();
        }
        self.timeline.before.clear();
        self.timeline.gone.clear();
        self.marks.before.clear();
        self.inputs.before.clear();
        self.requests.before.clear();
        self.new_data.clear();
        self.new_inputs.clear();
        self.admit_request = None;
        self.settle_requests.clear();
        self.new_branch = None;
        self.leaves = false;
        self.in_a_commit = false;
        done
    }

    /// The rows that the change touched, as they are to be stored. True for one that no longer changes with its run.
    async fn touched_rows(&mut self) -> Result<Vec<(Row, bool)>> {
        let ended = self.timeline.rows.iter().rev();
        let mut ended = ended.filter(|(_, placed)| placed.kind == Kind::End);
        let ended = ended.next().map_or(0, |(seq, _)| *seq);
        let changed = self.timeline.before.iter().map(|(id, _)| id.clone());
        let has_ended = |id: &&Rc<str>| self.leaves || self.timeline.places[*id] <= ended;
        let closing = self.timeline.open.iter().filter(has_ended).cloned();
        let ids: BTreeSet<Rc<str>> = changed.chain(closing).collect();
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let (seq, placed) = self.timeline.at(&id).expect("a touched row has a place");
            let (changed, stored) = (placed.changed, placed.stored);
            let mut row = match self.new_data.remove(&*id) {
                Some(data) => {
                    let mut row = Row {
                        id: id.to_string(),
                        ..Row::default()
                    };
                    row.holds(data)?;
                    row
                }
                None => self.stored_row(&id, stored).await?,
            };
            (row.seq, row.changed) = (seq, changed);
            let is_final = self.leaves || seq <= ended || matches!(stored, Stored::Entry(_));
            rows.push((row, is_final));
        }
        rows.sort_by_key(|(row, _)| row.seq);
        Ok(rows)
    }

    async fn store(&mut self, was: &Small, commits: impl Commits) -> Result<()> {
        let rows = self.touched_rows().await?;
        let small = &self.small;
        let marks: Vec<_> = self.marks.before.keys().cloned().collect();
        let (marked, new_inputs) = (&self.marks.now, std::mem::take(&mut self.new_inputs));
        let admit_request = self.admit_request.take();
        let settle_requests = std::mem::take(&mut self.settle_requests);
        let (open, timeline) = (&self.timeline.open, &self.timeline);
        let new_branch = self.new_branch.take();
        let commit = async |tx: &mut Tx<'_>| {
            macro_rules! keep {
                ($part:ident in $doc:ident) => {
                    if small.$part != was.$part {
                        tx.doc::<$doc>((), $doc::default).await?.kept = small.$part.clone();
                    }
                };
            }
            keep!(head in HeadDoc);
            if let Some(state) = &small.state
                && was.state.as_deref() != Some(state.as_str())
            {
                tx.doc::<StateDoc>((), StateDoc::default).await?.kept = state.clone();
            }
            keep!(outbox in OutboxDoc);
            keep!(waits in WaitsDoc);
            keep!(holds in HoldsDoc);
            keep!(parked in ParkedDoc);
            let mut tree = small.tree.clone();
            if let Some(fork) = new_branch {
                Rc::make_mut(&mut tree).grow(tx, timeline, fork).await?;
            }
            if tree != was.tree {
                tx.doc::<TreeDoc>((), TreeDoc::default).await?.kept = Tree::clone(&tree);
            }
            for id in marks {
                match marked.get(&id) {
                    Some(mark) => {
                        tx.doc::<MarkDoc>(id, MarkDoc::default).await?.kept = mark.clone();
                    }
                    None => tx.retire_doc::<MarkDoc>(id).await?,
                }
            }
            for (id, input) in new_inputs {
                tx.doc::<InputDoc>(id, InputDoc::default).await?.kept = input;
            }
            let mut stored = Vec::with_capacity(rows.len());
            for (row, is_final) in rows {
                let id = row.id.clone();
                let conversation = timeline.at(&id).map(|(_, placed)| placed.conversation);
                if !is_final {
                    tx.doc::<RowDoc>(id.clone(), RowDoc::default).await?.kept = row;
                    stored.push((id, Stored::Document));
                    continue;
                }
                if open.contains(&*id) {
                    tx.retire_doc::<RowDoc>(id.clone()).await?;
                }
                let entry = tx
                    .append_entry(conversation.unwrap_or(tree.live), row.entry()?)
                    .await?;
                stored.push((id, Stored::Entry(entry)));
            }
            let commit_entry = stored
                .iter()
                .rev()
                .find_map(|(_, place)| match *place {
                    Stored::Entry(id) => Some(id),
                    _ => None,
                })
                .unwrap_or(NO_ENTRY);
            let mut admitted_id = None;
            if let Some(mut req) = admit_request {
                let sub = tx
                    .create_submission(NewSubmission {
                        conversation: ROOT_CONVERSATION,
                        request_id: Some(req.id.clone()),
                        notify: None,
                        progress: req.initial_progress(commit_entry),
                    })
                    .await?;
                if req.status == super::RequestStatus::Pending {
                    req.submission_id = sub.0;
                    let id = req.id.clone();
                    admitted_id = Some((id.clone(), sub.0));
                    tx.doc::<RequestDoc>(id, RequestDoc::default).await?.kept = req;
                }
            }
            for req in settle_requests {
                if req.submission_id != 0 {
                    tx.settle_submission(
                        SubmissionId(req.submission_id),
                        req.settlement(commit_entry),
                    )
                    .await?;
                }
                tx.retire_doc::<RequestDoc>(req.id).await?;
            }
            Ok::<_, SessionError>((stored, tree, admitted_id))
        };
        let (stored, tree, admitted_id) = commits.store(commit).await?;
        self.small.tree = tree;
        if let Some((id, sub_id)) = admitted_id
            && let Some(req) = self.requests.now.get_mut(&id)
        {
            req.submission_id = sub_id;
        }
        for (id, stored) in stored {
            let (seq, mut placed) = self.timeline.take(&id).expect("a stored row has a place");
            placed.stored = stored;
            if let Stored::Entry(entry) = stored {
                placed.shown_from.get_or_insert(entry);
            }
            self.timeline.insert(seq, placed);
        }
        Ok(())
    }

    async fn load_state(&mut self) -> Result<&mut String> {
        if self.small.state.is_none() {
            let state = self
                .document::<StateDoc>(())
                .await?
                .unwrap_or_default()
                .kept;
            self.small.state = Some(state);
        }
        Ok(self.small.state.as_mut().expect("loaded above"))
    }

    async fn read_state(&self) -> Result<String> {
        match &self.small.state {
            Some(state) => Ok(state.clone()),
            None => Ok(self
                .document::<StateDoc>(())
                .await?
                .unwrap_or_default()
                .kept),
        }
    }

    async fn document<T: Document>(&self, of: T::Of) -> Result<Option<T>> {
        if !self.in_a_commit {
            return Ok(self.session.snapshot(of).await?);
        }
        let address = document_address::<T>(of);
        let found = self
            .session
            .read(|records| records.find_document(&address, Point::Current));
        let Some(found) = found.await? else {
            return Ok(None);
        };
        let id = found.document.id;
        let stored = self
            .session
            .read(|records| records.document(id, Point::Current));
        let value = stored.await?.map(|stored| stored.value);
        Ok(value.map(serde_json::from_value).transpose()?)
    }

    async fn stored_row(&self, id: &str, stored: Stored) -> Result<Row> {
        let row = match stored {
            Stored::Nowhere => None,
            Stored::Document => {
                let row = self.document::<RowDoc>(id.into()).await?;
                row.map(|RowDoc { kept: row }| row)
            }
            Stored::Entry(entry) => {
                let entry = self.session.read(|records| records.entry(entry)).await?;
                let data = entry.and_then(|stored| stored.entry.data);
                data.map(serde_json::from_value).transpose()?
            }
        };
        row.ok_or_else(|| format!("chatlog: entry {} is not stored", quote(id)).into())
    }

    async fn data_of(&self, placed: &Placed) -> Result<Data> {
        match self.new_data.get(&*placed.id) {
            Some(data) => Ok(data.clone()),
            None => self.stored_row(&placed.id, placed.stored).await?.data(),
        }
    }

    /// The data of a row on any branch.
    async fn load_data(&self, id: &str) -> Result<Data> {
        match self.timeline.at(id) {
            Some((_, placed)) => self.data_of(placed).await,
            None => Err(conflict(format!("no entry {}", quote(id)))),
        }
    }

    async fn input(&self, id: &str) -> Result<InputRow> {
        if let Some(input) = self.new_inputs.get(id) {
            return Ok(input.clone());
        }
        let input = self.document::<InputDoc>(id.into()).await?;
        let input = input.map(|InputDoc { kept: input }| input);
        input.ok_or_else(|| format!("chatlog: input {} is not stored", quote(id)).into())
    }

    fn set_input(&mut self, row: InputRow) {
        let id = row.input.id.clone();
        self.inputs.set(&id, Some(InputPlace::of(&row)));
        self.new_inputs.insert(id, row);
    }

    /// The inputs that the condition holds for, in their order.
    async fn inputs_where(
        &self,
        holds: impl Fn(&str, &InputPlace) -> bool,
    ) -> Result<Vec<InputRow>> {
        let found = self.inputs.now.iter().filter(|(id, at)| holds(id, at));
        let mut found: Vec<_> = found.map(|(id, at)| (at.seq, id)).collect();
        found.sort();
        let mut inputs = Vec::with_capacity(found.len());
        for (_, id) in found {
            inputs.push(self.input(id).await?);
        }
        Ok(inputs)
    }

    /// The sessions of agents that the chat goes on in, now or when it comes back to them.
    pub(super) fn agent_sessions(&self) -> BTreeSet<String> {
        self.small.agent_sessions()
    }
}

/// The same as of an open chat, without reading its rows.
pub(super) async fn agent_sessions(session: &Session) -> Result<BTreeSet<String>> {
    Ok(Small::read(session).await?.agent_sessions())
}

fn document_address<T: Document>(of: T::Of) -> DocumentAddress {
    let place = T::place(of);
    DocumentAddress {
        kind: T::KIND.into(),
        scope: place.lifetime.scope(),
        key: place.key,
    }
}

/// Reads every document of the kind, past the session's own memory of documents.
async fn each<T: Document>(
    session: &Session,
    mut take: impl FnMut(String, T) -> Result<()>,
) -> Result<()> {
    let query = DocumentQuery {
        scope: Scope::Conversation {
            conversation_id: ROOT_CONVERSATION,
        },
        at: Point::Current,
        kind: Some(T::KIND.into()),
    };
    let mut cursor = None;
    loop {
        let page = session.read(|records| records.scan_documents(query.clone(), PAGE, cursor));
        let page = page.await?;
        for record in page.items {
            let document = record.document;
            let stored = session.read(|records| records.document(document.id, Point::Current));
            if let Some((key, stored)) = document.key.zip(stored.await?) {
                take(key, serde_json::from_value(stored.value)?)?;
            }
        }
        cursor = page.next;
        if cursor.is_none() {
            return Ok(());
        }
    }
}
