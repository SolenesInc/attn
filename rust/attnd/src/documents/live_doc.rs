use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;

use attn_documents::livedoc::{
    Author, AuthorKind, Collab, Document, Edit, Op, Splice, Suggestion, Thread, ThreadMessage,
    WRITE_OUT_DELAY, diff, transform_both,
};
use attn_documents::notebook;
use attn_foundation::crashpoint;
use attn_protocol::{LiveDocOp as WireOp, LiveDocRefusedMessage};
use attn_rt::clock::{self, FuncTimer};
use attn_rt::golang;
use attn_store::{LiveDoc as Row, LiveDocOp as Journaled};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::doc_backing::{DocBacking, DocWrite};
use super::live_docs::Holder;
use super::refine::Refining;
use crate::daemon::Daemon;

const WRITE_OUT_TIMER: &str = "live-doc-write-out";
const CRASH_AFTER_WRITTEN: &str = "live-doc-written";
/// The client of the operations that the daemon makes itself: outside writes and journal entries.
pub const DAEMON_CLIENT: &str = "attn";
const INBOX: usize = 64;

pub type Borrowed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type Job = Box<dyn for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, ()> + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Splices,
    Revert,
    Review,
    Author,
    Suggest,
    Dismiss,
    ThreadOpen,
    ThreadReply,
    ThreadResolve,
    ThreadsPublish,
    Collab,
}

impl EntryKind {
    fn changes_text(self) -> bool {
        matches!(self, EntryKind::Splices | EntryKind::Revert)
    }

    fn is_collab_metadata(self) -> bool {
        matches!(
            self,
            EntryKind::ThreadOpen
                | EntryKind::ThreadReply
                | EntryKind::ThreadResolve
                | EntryKind::ThreadsPublish
                | EntryKind::Collab
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub rev: i64,
    pub kind: EntryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<Op>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<Edit>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub edit_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Suggestion>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suggestion_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<Thread>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thread_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<ThreadMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collab: Option<Collab>,
}

impl Entry {
    pub fn new(kind: EntryKind) -> Entry {
        Entry {
            rev: 0,
            kind,
            op: None,
            edit: None,
            edit_id: String::new(),
            suggestion: None,
            suggestion_id: String::new(),
            thread: None,
            thread_id: String::new(),
            thread_ids: Vec::new(),
            message_ids: Vec::new(),
            message: None,
            resolved: None,
            collab: None,
        }
    }

    pub fn splices(op: Op, edit: Option<Edit>) -> Entry {
        Entry {
            op: Some(op),
            edit,
            ..Entry::new(EntryKind::Splices)
        }
    }

    pub fn suggest(suggestion: Suggestion) -> Entry {
        Entry {
            suggestion: Some(suggestion),
            ..Entry::new(EntryKind::Suggest)
        }
    }

    /// Answers with the splices that the text went through.
    fn apply_to(&self, doc: &mut Document) -> Result<Vec<Splice>, String> {
        fn held<'a, T>(value: &'a Option<T>, name: &str) -> Result<&'a T, String> {
            value
                .as_ref()
                .ok_or_else(|| format!("an entry needs its {name}"))
        }
        let resolved = self.resolved.unwrap_or_default();
        match self.kind {
            EntryKind::Splices => {
                let op = held(&self.op, "op")?;
                doc.apply(op, &self.edit.clone().unwrap_or_else(Edit::by_user))?;
                return Ok(op.splices.clone());
            }
            EntryKind::Revert => return doc.revert(&self.edit_id),
            EntryKind::Review => doc.review(&self.edit_id)?,
            EntryKind::Author => {
                let named = held(&self.edit, "edit")?;
                let edit = doc.edits.get_mut(&named.id);
                edit.ok_or_else(|| format!("no edit {}", named.id))?.author = named.author.clone();
            }
            EntryKind::Suggest => doc.suggest(held(&self.suggestion, "suggestion")?.clone())?,
            EntryKind::Dismiss => doc.dismiss(&self.suggestion_id),
            EntryKind::ThreadOpen => doc.open_thread(held(&self.thread, "thread")?.clone())?,
            EntryKind::ThreadReply => {
                let message = held(&self.message, "message")?.clone();
                doc.reply_thread(&self.thread_id, message, resolved)?;
            }
            EntryKind::ThreadResolve => doc.resolve_thread(&self.thread_id, resolved)?,
            EntryKind::ThreadsPublish => {
                doc.publish_thread_drafts(&self.thread_ids, &self.message_ids);
            }
            EntryKind::Collab => doc.collab.clone_from(&self.collab),
        }
        Ok(Vec::new())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Reconcile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report: Option<Author>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    awaiting: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    absorbed: String,
    /// Turns the text of the row into the text whose hash is `absorbed`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    outside: Vec<Splice>,
}

impl Reconcile {
    fn json(&self) -> String {
        golang::json(self).expect("a reconcile state is JSON")
    }

    fn absorbed_text(&self, row_text: &str, content: Option<&str>) -> Option<String> {
        let is_it = |text: &str| notebook::hash(text.as_bytes()) == self.absorbed;
        if let Some(content) = content.filter(|content| is_it(content)) {
            return Some(content.to_owned());
        }
        let mut document = Document::new(row_text);
        let outside = Op {
            splices: self.outside.clone(),
            ..Op::default()
        };
        document.apply(&outside, &Edit::by_user()).ok()?;
        Some(document.fragment.text).filter(|text| is_it(text))
    }
}

pub struct Replayed {
    pub document: Document,
    written_text: String,
    reconcile: Reconcile,
    rev: i64,
    text_rev: i64,
    history: Vec<Entry>,
}

pub fn decode_live_doc_row(row: &Row) -> Result<Replayed, String> {
    let mut document =
        Document::read(&row.written).map_err(|err| format!("read its row: {err}"))?;
    let reconcile = serde_json::from_str(&row.reconcile)
        .map_err(|err| format!("read its reconcile state: {err}"))?;
    let written_text = document.fragment.text.clone();
    let (mut rev, mut text_rev) = (row.written_rev, row.written_rev);
    let mut history = Vec::with_capacity(row.ops.len());
    for op in &row.ops {
        let entry: Entry = serde_json::from_str(&op.entry)
            .map_err(|err| format!("read its journal at rev {}: {err}", op.rev))?;
        entry
            .apply_to(&mut document)
            .map_err(|err| format!("replay its journal at rev {}: {err}", op.rev))?;
        rev = op.rev;
        if entry.kind.changes_text() {
            text_rev = op.rev;
        }
        history.push(entry);
    }
    Ok(Replayed {
        document,
        written_text,
        reconcile,
        rev,
        text_rev,
        history,
    })
}

fn change_size(a: &str, b: &str) -> usize {
    diff(a, b)
        .iter()
        .map(|splice| splice.del + splice.ins.len())
        .sum()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Serialize)]
struct OpsMessage<'a> {
    event: &'static str,
    doc: &'a str,
    client: &'a str,
    entries: &'a [Entry],
}

#[derive(Default, Serialize)]
struct SnapshotMessage<'a> {
    event: &'static str,
    success: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    request_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rev: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    document: Option<&'a Document>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_op_applied: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    since_entries: Vec<Entry>,
}

const SNAPSHOT: &str = "live_doc_snapshot";

/// What a client that opens a document has of it already.
pub struct Joining {
    pub request_id: String,
    pub profile_id: String,
    pub since_rev: Option<i64>,
    pub pending_op_id: String,
}

/// An open document, whose work runs one piece after the other on a task of its own.
#[derive(Clone)]
pub struct LiveDoc {
    id: Arc<str>,
    inbox: mpsc::Sender<Job>,
    closed: CancellationToken,
}

impl LiveDoc {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub async fn closed(&self) {
        self.closed.cancelled().await;
    }

    /// False when the document has closed, and the work is dropped.
    pub async fn post(
        &self,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, ()> + Send + 'static,
    ) -> bool {
        self.inbox.send(Box::new(work)).await.is_ok()
    }

    /// Nothing when the document closed before it ran the work.
    pub async fn call<T: Send + 'static>(
        &self,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, T> + Send + 'static,
    ) -> Option<T> {
        let (answer, answered) = oneshot::channel();
        self.post(move |actor| {
            Box::pin(async move {
                let _ = answer.send(work(actor).await);
            })
        })
        .await;
        answered.await.ok()
    }

    pub async fn write_out_now(&self) {
        self.post(|actor| Box::pin(actor.write_out_now())).await;
    }

    pub async fn report(&self, author: Author) -> bool {
        self.post(|actor| Box::pin(actor.reported(author))).await
    }
}

pub struct Actor {
    pub(super) d: Arc<Daemon>,
    doc: LiveDoc,
    jobs: Option<mpsc::Receiver<Job>>,
    _closes: DropGuard,
    backing: DocBacking,
    load_error: Option<String>,
    pub(super) document: Document,
    pub(super) rev: i64,
    written_rev: i64,
    text_rev: i64,
    file_rev: i64,
    /// What the file held when attn last wrote it or took in an outside write.
    file_text: String,
    /// The operations that turn `file_text` into the text of the document.
    unwritten: Vec<Op>,
    /// The text that the stored row holds.
    row_text: String,
    pub(super) history: Vec<Entry>,
    pub(super) floors: HashMap<String, i64>,
    pub(super) publishing: std::collections::HashSet<String>,
    reconciling: Reconcile,
    write_out_timer: Option<FuncTimer>,
    pub(super) refining: HashMap<String, Refining>,
    pub(super) refine_runs: u64,
    ended: bool,
}

struct WroteOut {
    wrote: bool,
    /// Whether the file is there, once that is known.
    exists: Option<bool>,
}

impl Actor {
    pub fn new(d: &Arc<Daemon>, id: String, backing: DocBacking) -> (LiveDoc, Actor) {
        let (inbox, jobs) = mpsc::channel(INBOX);
        let closed = CancellationToken::new();
        let doc = LiveDoc {
            id: id.into(),
            inbox,
            closed: closed.clone(),
        };
        let actor = Actor {
            d: d.clone(),
            doc: doc.clone(),
            jobs: Some(jobs),
            _closes: closed.drop_guard(),
            backing,
            load_error: None,
            document: Document::default(),
            rev: 0,
            written_rev: 0,
            text_rev: 0,
            file_rev: 0,
            file_text: String::new(),
            unwritten: Vec::new(),
            row_text: String::new(),
            history: Vec::new(),
            floors: HashMap::new(),
            publishing: std::collections::HashSet::new(),
            reconciling: Reconcile::default(),
            write_out_timer: None,
            refining: HashMap::new(),
            refine_runs: 0,
            ended: false,
        };
        (doc, actor)
    }

    pub fn id(&self) -> &str {
        self.doc.id()
    }

    pub fn handle(&self) -> LiveDoc {
        self.doc.clone()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn text(&self) -> &str {
        &self.document.fragment.text
    }

    pub fn file_text(&self) -> &str {
        &self.file_text
    }

    pub fn file_hash(&self) -> String {
        notebook::hash(self.file_text.as_bytes())
    }

    pub fn backing(&self) -> &DocBacking {
        &self.backing
    }

    /// Whether this is the text of the document or of its file already.
    pub fn knows(&self, content: &str) -> bool {
        self.load_error.is_none() && (content == self.text() || content == self.file_text)
    }

    pub(super) fn logf(&self, line: &str) {
        self.d
            .logf(&format!("live document {}: {line}", self.backing.key()));
    }

    pub async fn run(mut self) {
        let Some(mut jobs) = self.jobs.take() else {
            return;
        };
        if let Err(err) = self.load().await {
            self.logf(&err);
            self.load_error = Some(err);
        }
        let stopping = self.d.life.done().clone();
        while !self.ended {
            let job = tokio::select! {
                biased;
                () = stopping.cancelled() => return,
                job = jobs.recv() => job,
            };
            let Some(job) = job else {
                return;
            };
            job(&mut self).await;
        }
    }

    async fn forget_missing(&mut self, key: &str) -> Result<(), String> {
        let store = &self.d.store;
        store
            .delete_live_doc(key)
            .await
            .map_err(|err| err.to_string())?;
        self.d.open_documents.live.set_collab(&self.backing, None);
        Err(format!("{} does not exist", self.backing.display()))
    }

    async fn load(&mut self) -> Result<(), String> {
        let key = self.backing.key();
        let d = self.d.clone();
        let row = d
            .store
            .live_doc(&key)
            .await
            .map_err(|err| err.to_string())?;
        let content = self.backing.read(&d, d.life.ctx()).await?;
        let Some(row) = row else {
            let Some(content) = content else {
                return Err(format!("{} does not exist", self.backing.display()));
            };
            let newest = d.store.max_live_doc_op_rev(&key).await;
            let newest = newest.map_err(|err| err.to_string())?;
            self.document = Document::new(&content);
            self.file_text = content;
            if newest > 0 {
                self.rev = newest + 1;
                (self.written_rev, self.file_rev, self.text_rev) = (self.rev, self.rev, self.rev);
            }
            return self.store_written().await;
        };
        if content.is_none() && row.ops.is_empty() {
            return self.forget_missing(&key).await;
        }
        let replayed = decode_live_doc_row(&row)?;
        if content.is_none() && replayed.text_rev <= row.written_rev {
            return self.forget_missing(&key).await;
        }
        self.document = replayed.document;
        self.reconciling = replayed.reconcile;
        self.history = replayed.history;
        (self.rev, self.text_rev) = (replayed.rev, replayed.text_rev);
        (self.written_rev, self.file_rev) = (row.written_rev, row.written_rev);
        let live = &d.open_documents.live;
        live.set_collab(&self.backing, self.document.collab.as_ref());
        self.row_text.clone_from(&replayed.written_text);
        self.file_text = replayed.written_text;
        self.unwritten = self.history.iter().filter_map(|e| e.op.clone()).collect();
        let absorbed = self
            .reconciling
            .absorbed_text(&self.row_text, content.as_deref());
        if let Some(absorbed) = absorbed {
            self.unwritten = vec![Op {
                client: DAEMON_CLIENT.to_owned(),
                splices: diff(&absorbed, self.text()),
                ..Op::default()
            }];
            self.file_text = absorbed;
        }
        if let Some(content) = &content
            && self.rev > self.written_rev
            && change_size(self.text(), content) < change_size(&self.file_text, content)
        {
            (self.file_text, self.file_rev) = (self.text().to_owned(), self.rev);
            self.unwritten.clear();
        }
        self.fail_waiting("attn restarted before the model answered")
            .await;
        if self.text_rev > self.file_rev || content.is_some_and(|content| content != self.file_text)
        {
            self.write_out_now().await;
        }
        Ok(())
    }

    async fn store_written(&mut self) -> Result<(), String> {
        let written = golang::json(&self.document).map_err(|err| err.to_string())?;
        let (key, reconcile) = (self.backing.key(), self.reconciling.json());
        let write = self
            .d
            .store
            .write_live_doc(&key, self.rev, &written, &reconcile);
        write.await.map_err(|err| err.to_string())?;
        self.row_text.clone_from(&self.document.fragment.text);
        Ok(())
    }

    /// Applies the entry, keeps it in the journal and tells every client. An entry that is not kept changes nothing.
    pub async fn sequence(&mut self, mut entry: Entry, client: &str) -> Result<(), String> {
        let mut next = self.document.clone();
        let splices = entry.apply_to(&mut next)?;
        if entry.kind == EntryKind::Revert {
            entry.op = Some(Op {
                id: String::new(),
                base: self.rev as usize,
                client: client.to_owned(),
                splices,
            });
        }
        entry.rev = self.rev + 1;
        let key = self.backing.key();
        let kept = match golang::json(&entry) {
            Ok(json) => {
                let op = Journaled {
                    rev: entry.rev,
                    entry: json,
                };
                let reconcile = self.reconciling.json();
                let append = self.d.store.append_live_doc_op(&key, op, &reconcile);
                append.await.map_err(|err| err.to_string())
            }
            Err(err) => Err(err.to_string()),
        };
        if let Err(err) = kept {
            self.logf(&format!("journal rev {}: {err}", entry.rev));
            return Err(format!("the daemon could not keep it: {err}"));
        }
        self.document = next;
        let live = &self.d.open_documents.live;
        if entry.kind == EntryKind::Collab {
            live.set_collab(&self.backing, self.document.collab.as_ref());
        }
        self.rev = entry.rev;
        if entry.kind.changes_text() {
            self.text_rev = entry.rev;
        }
        for (client_id, conn) in live.members(self.id()) {
            let message = OpsMessage {
                event: "live_doc_ops",
                doc: self.id(),
                client: &client_id,
                entries: std::slice::from_ref(&entry),
            };
            self.d.send_to_client(&conn, &message);
        }
        let writes_out = !entry.kind.is_collab_metadata();
        self.unwritten.extend(entry.op.clone());
        self.history.push(entry);
        if writes_out {
            self.arm_write_out();
        }
        Ok(())
    }

    pub async fn find_committed_op(&self, op_id: &str) -> Option<Entry> {
        if op_id.is_empty() {
            return None;
        }
        let is_it = |entry: &&Entry| entry.op.as_ref().is_some_and(|op| op.id == op_id);
        if let Some(entry) = self.history.iter().rev().find(is_it) {
            return Some(entry.clone());
        }
        let key = self.backing.key();
        let row = self.d.store.find_live_doc_op(&key, op_id).await;
        serde_json::from_str(&row.ok()??.entry).ok()
    }

    async fn entries_since(&self, since: i64) -> Option<Vec<Entry>> {
        if since < 0 || since >= self.rev {
            return None;
        }
        let whole = |entries: &[Entry]| {
            entries.len() as i64 == self.rev - since
                && (since + 1..)
                    .zip(entries)
                    .all(|(rev, entry)| entry.rev == rev)
        };
        let later = self.history.iter().filter(|entry| entry.rev > since);
        let later: Vec<Entry> = later.cloned().collect();
        if whole(&later) {
            return Some(later);
        }
        let key = self.backing.key();
        let rows = self.d.store.live_doc_ops_since(&key, since);
        let read = |row: Journaled| {
            let entry = serde_json::from_str(&row.entry).ok()?;
            Some(Entry {
                rev: row.rev,
                ..entry
            })
        };
        let entries: Option<Vec<Entry>> = rows.await.ok()?.into_iter().map(read).collect();
        entries.filter(|entries| whole(entries))
    }

    async fn send_snapshot(&self, client_id: &str, joining: &Joining) {
        let live = &self.d.open_documents.live;
        let Some(conn) = live.member(self.id(), client_id) else {
            return;
        };
        let mut message = SnapshotMessage {
            event: SNAPSHOT,
            success: self.load_error.is_none(),
            request_id: &joining.request_id,
            error: self.load_error(),
            ..SnapshotMessage::default()
        };
        if message.success {
            message.doc = Some(self.id());
            message.path = Some(self.backing.display());
            message.client = Some(client_id);
            message.rev = Some(self.rev);
            message.document = Some(&self.document);
            if !joining.pending_op_id.is_empty() {
                let committed = self.find_committed_op(&joining.pending_op_id).await;
                message.pending_op_applied = Some(committed.is_some());
            }
            if let Some(since) = joining.since_rev {
                message.since_entries = self.entries_since(since).await.unwrap_or_default();
            }
        }
        self.d.send_to_client(&conn, &message);
    }

    pub async fn join(&mut self, client_id: &str, joining: Joining) {
        let collab = self.document.collab.as_ref();
        let of_another =
            collab.is_some_and(|collab| collab.active && collab.profile_id != joining.profile_id);
        if self.load_error.is_none() && of_another {
            let live = &self.d.open_documents.live;
            if let Some(conn) = live.member(self.id(), client_id) {
                let message = SnapshotMessage {
                    event: SNAPSHOT,
                    request_id: &joining.request_id,
                    error: Some("another profile is already collaborating on this document"),
                    ..SnapshotMessage::default()
                };
                self.d.send_to_client(&conn, &message);
            }
            self.let_go(client_id).await;
            return;
        }
        if self.load_error.is_none() {
            self.floors.insert(client_id.to_owned(), self.rev);
        }
        self.send_snapshot(client_id, &joining).await;
        if self.load_error.is_some() {
            self.let_go(client_id).await;
        }
    }

    async fn let_go(&mut self, client_id: &str) {
        let holder = Holder::Client(client_id.to_owned());
        if let Some(last) = self.d.open_documents.live.forget(self.id(), &holder) {
            self.left(&holder, last).await;
        }
    }

    pub async fn left(&mut self, holder: &Holder, last: bool) {
        if let Holder::Client(client_id) = holder {
            self.floors.remove(client_id);
        }
        if last {
            self.close().await;
        } else {
            self.trim_history();
        }
    }

    pub fn refuse(&self, client_id: &str, op_id: &str, err: &str) {
        let live = &self.d.open_documents.live;
        if let Some(conn) = live.member(self.id(), client_id) {
            let message = LiveDocRefusedMessage {
                doc: self.id().to_owned(),
                client: client_id.to_owned(),
                error: err.to_owned(),
                op_id: (!op_id.is_empty()).then(|| op_id.to_owned()),
                ..LiveDocRefusedMessage::default()
            };
            self.d.send_to_client(&conn, &message);
        }
    }

    pub async fn receive_op(&mut self, client_id: &str, op: WireOp) {
        if let Err(err) = self.take_op(client_id, &op).await {
            self.refuse(client_id, &op.id, &err);
        }
    }

    async fn take_op(&mut self, client_id: &str, op: &WireOp) -> Result<(), String> {
        let Some(&floor) = self.floors.get(client_id) else {
            return Err("this client has not opened the document".to_owned());
        };
        if op.id.is_empty() {
            return Err("an op needs an id".to_owned());
        }
        if let Some(mut existing) = self.find_committed_op(&op.id).await {
            existing.rev = existing.rev.min(self.rev);
            self.floors
                .insert(client_id.to_owned(), floor.max(existing.rev));
            let live = &self.d.open_documents.live;
            if let Some(conn) = live.member(self.id(), client_id) {
                let message = OpsMessage {
                    event: "live_doc_ops",
                    doc: self.id(),
                    client: client_id,
                    entries: &[existing],
                };
                self.d.send_to_client(&conn, &message);
            }
            return Ok(());
        }
        if op.base > self.rev {
            return Err(format!("base {} is past rev {}", op.base, self.rev));
        }
        if op.base < floor {
            return Err(format!(
                "base {} is before rev {floor}, which confirmed this client's last op; keep one op in flight",
                op.base
            ));
        }
        let mut splices = Vec::new();
        for (i, splice) in op.splices.iter().flatten().enumerate() {
            let del = splice.del.unwrap_or_default();
            let (Ok(at), Ok(del)) = (usize::try_from(splice.at), usize::try_from(del)) else {
                return Err(format!(
                    "splice {i}: {del} bytes at {} do not fit in {} bytes of text",
                    splice.at,
                    self.text().len()
                ));
            };
            let ins = splice.ins.clone().unwrap_or_default();
            splices.push(Splice { at, del, ins });
        }
        let op = self.transformed(Op {
            id: op.id.clone(),
            base: op.base as usize,
            client: client_id.to_owned(),
            splices,
        });
        self.sequence(Entry::splices(op, None), client_id).await?;
        self.floors.insert(client_id.to_owned(), self.rev);
        self.trim_history();
        Ok(())
    }

    fn transformed(&self, mut op: Op) -> Op {
        let since = op.base as i64;
        for entry in self.history.iter().filter(|entry| entry.rev > since) {
            if let Some(earlier) = &entry.op {
                op = op.transform(earlier);
            }
        }
        op.base = self.rev as usize;
        op
    }

    fn trim_history(&mut self) {
        let floors = self.floors.values().copied();
        let floor = floors
            .min()
            .map_or(self.file_rev, |floor| floor.min(self.file_rev));
        let kept = self.history.iter().position(|entry| entry.rev > floor);
        self.history.drain(..kept.unwrap_or(self.history.len()));
    }

    pub async fn receive_review(&mut self, client_id: &str, edits: Vec<String>) {
        for edit_id in edits {
            let entry = Entry {
                edit_id: edit_id.clone(),
                ..Entry::new(EntryKind::Review)
            };
            if let Err(err) = self.sequence(entry, client_id).await {
                self.refuse(client_id, "", &format!("review {edit_id}: {err}"));
                return;
            }
        }
    }

    pub async fn receive_revert(&mut self, client_id: &str, edit_id: String) {
        let entry = Entry {
            edit_id: edit_id.clone(),
            ..Entry::new(EntryKind::Revert)
        };
        if let Err(err) = self.sequence(entry, client_id).await {
            self.refuse(client_id, "", &format!("revert {edit_id}: {err}"));
        }
    }

    fn arm_write_out(&mut self) {
        let doc = self.handle();
        let write = move || Box::pin(async move { doc.write_out_now().await }) as _;
        let (life, clock) = (&self.d.life, &self.d.clock);
        self.write_out_timer = None;
        self.write_out_timer =
            Some(life.after_func(clock, WRITE_OUT_TIMER, WRITE_OUT_DELAY, write));
    }

    pub async fn write_out_now(&mut self) {
        if self.write_out().await.wrote {
            self.backing.notify_changed(&self.d).await;
        }
    }

    pub async fn sync_file(&mut self) -> Result<(), String> {
        if self.text_rev > self.file_rev {
            self.write_out_now().await;
        }
        if self.text_rev > self.file_rev {
            return Err("the document holds the change, but attn could not write its file yet; the daemon log says why".to_owned());
        }
        Ok(())
    }

    async fn write_out(&mut self) -> WroteOut {
        self.write_out_timer = None;
        let mut out = WroteOut {
            wrote: false,
            exists: None,
        };
        if self.load_error.is_some() {
            return out;
        }
        let d = self.d.clone();
        let holds = 'held: {
            let content = match self.backing.read(&d, d.life.ctx()).await {
                Ok(content) => content,
                Err(err) => {
                    self.logf(&format!("read for write-out: {err}"));
                    return out;
                }
            };
            out.exists = Some(content.is_some());
            let is_outside_write = content
                .as_ref()
                .is_some_and(|content| content != self.text() && *content != self.file_text);
            if is_outside_write {
                let outside = content.as_deref().unwrap_or_default();
                if let Err(err) = self.reconcile(outside).await {
                    self.logf(&format!("reconcile an outside write: {err}"));
                    return out;
                }
            } else {
                self.reconciling.report = None;
            }
            match &content {
                Some(content) if content == self.text() => break 'held true,
                None if self.text_rev <= self.file_rev => break 'held false,
                _ => {}
            }
            let base = content.map(|content| notebook::hash(content.as_bytes()));
            let base = base.unwrap_or_default();
            let text = self.text().to_owned();
            let write = self.backing.write(&d, d.life.ctx(), &text, &base);
            match write.await {
                Err(err) => {
                    self.logf(&format!("write-out: {err}"));
                    return out;
                }
                Ok(DocWrite::Conflict) => {
                    self.logf(
                        "an outside write landed during write-out; the watcher reconciles it",
                    );
                    return out;
                }
                Ok(DocWrite::Written { hash, version }) => {
                    (out.wrote, out.exists) = (true, Some(true));
                    self.backing.after_write(&d, &text, &hash, version).await;
                    crashpoint::at(CRASH_AFTER_WRITTEN).await;
                    break 'held true;
                }
            }
        };
        if holds {
            self.file_text = self.text().to_owned();
            self.file_rev = self.rev;
            self.unwritten.clear();
            self.reconciling.absorbed.clear();
            self.reconciling.outside.clear();
            self.trim_history();
            match self.store_written().await {
                Ok(()) => {
                    self.written_rev = self.rev;
                    self.write_out_timer = None;
                }
                Err(err) => self.logf(&format!("store its row: {err}")),
            }
        }
        out
    }

    async fn reconcile(&mut self, content: &str) -> Result<(), String> {
        let mut op = Op {
            id: new_id(),
            base: self.rev as usize,
            client: DAEMON_CLIENT.to_owned(),
            splices: diff(&self.file_text, content),
        };
        let mut unwritten = self.unwritten.clone();
        for ours in &mut unwritten {
            let outside_first = op.client < ours.client;
            (op.splices, ours.splices) = transform_both(&op.splices, &ours.splices, outside_first);
        }
        let mut edit = Edit {
            id: new_id(),
            activity: "File write".to_owned(),
            at: clock::process().wall().into(),
            ..Edit::default()
        };
        let before = self.reconciling.clone();
        match self.reconciling.report.take() {
            Some(author) => {
                edit.author = author;
                self.reconciling.awaiting.clear();
            }
            None => self.reconciling.awaiting.clone_from(&edit.id),
        }
        self.reconciling.absorbed = notebook::hash(content.as_bytes());
        self.reconciling.outside = diff(&self.row_text, content);
        let sequenced = self
            .sequence(Entry::splices(op, Some(edit)), DAEMON_CLIENT)
            .await;
        if sequenced.is_err() {
            self.reconciling = before;
        } else {
            (self.file_text, self.unwritten) = (content.to_owned(), unwritten);
        }
        sequenced
    }

    pub async fn reported(&mut self, author: Author) {
        if self.load_error.is_some() {
            return;
        }
        let awaiting = self.document.edits.get(&self.reconciling.awaiting);
        if let Some(edit) = awaiting.filter(|edit| edit.author.kind == AuthorKind::Unknown) {
            let entry = Entry {
                edit: Some(Edit {
                    author,
                    ..edit.clone()
                }),
                ..Entry::new(EntryKind::Author)
            };
            self.reconciling.awaiting.clear();
            if let Err(err) = self.sequence(entry, DAEMON_CLIENT).await {
                self.logf(&format!("claim an outside write: {err}"));
            }
            return;
        }
        self.reconciling.report = Some(author);
        self.reconciling.awaiting.clear();
        let (key, reconcile) = (self.backing.key(), self.reconciling.json());
        if let Err(err) = self.d.store.set_live_doc_reconcile(&key, &reconcile).await {
            self.logf(&format!("keep a report: {err}"));
        }
    }

    fn has_retained_state(&self) -> bool {
        let document = &self.document;
        !document.edits.is_empty()
            || !document.suggestions.is_empty()
            || !document.threads.is_empty()
            || document.collab.as_ref().is_some_and(|collab| collab.active)
    }

    async fn close(&mut self) {
        let mut wrote = false;
        if self.load_error.is_none() {
            self.fail_waiting("stopped when the note closed before the model answered")
                .await;
            let gone = if self.text_rev > self.file_rev {
                let out = self.write_out().await;
                wrote = out.wrote;
                let settled = self.rev == self.written_rev;
                match out.exists.filter(|_| settled) {
                    Some(true) => (!self.has_retained_state()).then_some(true),
                    exists => exists,
                }
            } else {
                (!self.has_retained_state()).then_some(true)
            };
            if let Some(exists) = gone {
                self.close_row(exists).await;
            }
        }
        self.d.open_documents.live.remove(self.id());
        self.ended = true;
        if wrote {
            self.backing.notify_changed(&self.d).await;
        }
    }

    async fn close_row(&self, exists: bool) {
        let (store, key) = (&self.d.store, self.backing.key());
        let closed = if exists {
            store.close_live_doc_keep_ops(&key).await
        } else {
            store.delete_live_doc(&key).await
        };
        if let Err(err) = closed {
            self.logf(&format!("close its row: {err}"));
        }
        self.d.open_documents.live.set_collab(&self.backing, None);
    }

    pub async fn move_to(&mut self, rel: &str) {
        let old_key = self.backing.key();
        let next = self.backing.moved(rel);
        let new_key = next.key();
        if new_key == old_key {
            return;
        }
        if let Err(err) = self.d.store.move_live_doc(&old_key, &new_key).await {
            self.logf(&format!("follow it to {new_key}: {err}"));
            return;
        }
        let live = &self.d.open_documents.live;
        live.move_to(self.id(), &old_key, &next);
        self.backing = next;
        let joining = Joining {
            request_id: String::new(),
            profile_id: String::new(),
            since_rev: None,
            pending_op_id: String::new(),
        };
        for client_id in self.floors.keys() {
            self.send_snapshot(client_id, &joining).await;
        }
    }

    pub fn rehost(&mut self, old: &str, new: &str) {
        if let Some(next) = self.backing.rehosted(old, new) {
            let old_key = self.backing.key();
            let live = &self.d.open_documents.live;
            live.rehost(self.id(), &old_key, &next);
            self.backing = next;
        }
    }

    pub async fn discard(&mut self, reason: &str) {
        self.write_out_timer = None;
        for (client_id, conn) in self.d.open_documents.live.take_out(self.id()) {
            let message = LiveDocRefusedMessage {
                doc: self.id().to_owned(),
                client: client_id,
                error: reason.to_owned(),
                ..LiveDocRefusedMessage::default()
            };
            self.d.send_to_client(&conn, &message);
        }
        self.file_rev = self.text_rev;
        self.ended = true;
        if let Err(err) = self.d.store.delete_live_doc(&self.backing.key()).await {
            self.logf(&format!("delete its row: {err}"));
        }
        self.d.open_documents.live.set_collab(&self.backing, None);
    }
}
