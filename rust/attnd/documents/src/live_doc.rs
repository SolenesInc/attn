use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::livedoc::{Author, AuthorKind, Document, Edit, Op, Splice, diff};
use attn_documents::notebook;
use attn_protocol::{LiveDocOp as WireOp, LiveDocRefusedMessage};
use attn_store::{LiveDoc as Row, LiveDocOp as Journaled};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::prelude::*;
use attnd_base::documents::live_doc::{DAEMON_CLIENT, OpsMessage};
use attnd_base::documents::live_docs::Holder;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;
use attnd_state::documents::live_doc::{Actor, Entry, EntryKind, LiveDoc, LoadError, Reconcile};

const INBOX: usize = 64;

#[methods]
impl Reconcile {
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

#[methods]
impl LiveDoc {
    pub async fn report(&self, author: Author) -> bool {
        self.post(|actor| Box::pin(actor.reported(author))).await
    }
}

#[methods]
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

    pub fn document(&self) -> &Document {
        &self.document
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

    pub async fn run(mut self) {
        let Some(mut jobs) = self.jobs.take() else {
            return;
        };
        if let Err(err) = self.load().await {
            self.logf(err.as_str());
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

    async fn forget_missing(&mut self, key: &str) -> Result<(), LoadError> {
        let store = &self.d.store;
        store
            .delete_live_doc(key)
            .await
            .map_err(|err| LoadError::Other(err.to_string()))?;
        self.d.open_documents.live.set_collab(&self.backing, None);
        Err(LoadError::Missing(format!(
            "{} does not exist",
            self.backing.display()
        )))
    }

    async fn load(&mut self) -> Result<(), LoadError> {
        let key = self.backing.key();
        let d = self.d.clone();
        let row = d
            .store
            .live_doc(&key)
            .await
            .map_err(|err| LoadError::Other(err.to_string()))?;
        let content = self
            .backing
            .read(&d, d.life.ctx())
            .await
            .map_err(LoadError::Other)?;
        let Some(row) = row else {
            let Some(content) = content else {
                return Err(LoadError::Missing(format!(
                    "{} does not exist",
                    self.backing.display()
                )));
            };
            let newest = d.store.max_live_doc_op_rev(&key).await;
            let newest = newest.map_err(|err| LoadError::Other(err.to_string()))?;
            self.document = Document::new(&content);
            self.file_text = content;
            if newest > 0 {
                self.rev = newest + 1;
                (self.written_rev, self.file_rev, self.text_rev) = (self.rev, self.rev, self.rev);
            }
            return self.store_written().await.map_err(LoadError::Other);
        };
        if content.is_none() && row.ops.is_empty() {
            return self.forget_missing(&key).await;
        }
        let replayed = decode_live_doc_row(&row).map_err(LoadError::Other)?;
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

    pub async fn sync_file(&mut self) -> Result<(), String> {
        if self.text_rev > self.file_rev {
            self.write_out_now().await;
        }
        if self.text_rev > self.file_rev {
            return Err("the document holds the change, but attn could not write its file yet; the daemon log says why".to_owned());
        }
        Ok(())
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
