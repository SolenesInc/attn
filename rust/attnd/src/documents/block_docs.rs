use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::sync::Arc;

use attn_documents::attndoc::{self, BlockOp, Doc, FallbackReason, ParseOutcome};
use attn_documents::livedoc::{Author, AuthorKind, Collab, Edit, ThreadMessage, Time};
use attn_documents::notebook;
use attn_foundation::who::Actor;
use attn_protocol::{
    DocBlockCloseMessage, DocBlockCommentMessage, DocBlockCommittedOp, DocBlockOpMessage,
    DocBlockOpenMessage, DocBlockOpsMessage, DocBlockRefusedMessage, DocBlockReplyMessage,
    DocBlockSnapshotMessage, DocBlockThreadResultMessage,
};
use attn_rt::gojson;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{self, filepath};
use attn_rt::receive::{From, Refusal};
use attn_rt::{CancelCtx, pausepoint};
use attn_store::AttnDocSidecarOp;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::commands_doc::{AGENT_EDIT_ACTIVITY, new_thread_id, wire};
use super::doc_backing::{DocBacking, DocWrite};
use super::live_doc::{DAEMON_CLIENT, new_id};
use super::live_docs::{LEFT_PROFILE, Opening, shows};
use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;
use crate::pausepoints;

const CHANGED_ON_DISK: &str = "document changed on disk; reopen to resync";
const NOT_OPEN: &str = "document is not open";
const NOT_OPENED: &str = "this client has not opened the document";
const APP_ONLY: &str =
    "opening a document outside the Notebook requires the authenticated attn app client";

/// The attn documents that are open, by the profile and the key of each.
#[derive(Default)]
pub struct BlockDocs(Mutex<Registry>);

#[derive(Default)]
struct Registry {
    by_key: HashMap<(String, String), String>,
    by_id: HashMap<String, Open>,
}

struct Open {
    doc: Arc<BlockDoc>,
    holds: usize,
    members: HashMap<String, Arc<WsClient>>,
}

pub struct BlockDoc {
    id: String,
    profile_id: String,
    backing: Mutex<DocBacking>,
    /// Held while its file and its sidecar are read and written, so that its revisions follow one another.
    pub state: tokio::sync::Mutex<BlockState>,
}

impl BlockDoc {
    fn backing(&self) -> DocBacking {
        self.backing.lock().clone()
    }
}

pub struct BlockState {
    loaded: bool,
    file_hash: String,
    pub rev: i64,
    pub doc: Doc,
    pub stamp: String,
    fallback: Option<FallbackReason>,
    repaired_ids: usize,
    sidecar: Sidecar,
}

fn empty_doc() -> Doc {
    Doc {
        v: attndoc::SCHEMA_VERSION,
        page: None,
        blocks: Vec::new(),
        extra: Default::default(),
    }
}

impl Default for BlockState {
    fn default() -> BlockState {
        BlockState {
            loaded: false,
            file_hash: String::new(),
            rev: 0,
            doc: empty_doc(),
            stamp: String::new(),
            fallback: None,
            repaired_ids: 0,
            sidecar: Sidecar::default(),
        }
    }
}

impl BlockState {
    pub fn is_malformed(&self) -> bool {
        self.fallback.is_some() || self.repaired_ids > 0
    }

    fn commit(&mut self, doc: Doc, file_hash: String, stamp: String, rev: i64) {
        self.doc = doc;
        self.file_hash = file_hash;
        self.stamp = stamp;
        self.rev = rev;
        self.repaired_ids = 0;
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Sidecar {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    edits: BTreeMap<String, Edit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    spans: Vec<AttributionSpan>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    threads: Vec<BlockThread>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    suggestions: Vec<BlockSuggestion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collab: Option<Collab>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct AttributionSpan {
    block_id: String,
    start: i64,
    end: i64,
    edit_id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct BlockThread {
    id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    block_id: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    start: i64,
    #[serde(skip_serializing_if = "gojson::is_default")]
    end: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    quoted_text: String,
    kind: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    resolved: bool,
    messages: Vec<ThreadMessage>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct BlockSuggestion {
    id: String,
    block_id: String,
    start: i64,
    end: i64,
    old_text: String,
    new_text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    note: String,
    author: Author,
    created_at: Time,
}

fn offset_through_splice(mut pos: i64, at: i64, del: i64, ins: i64) -> i64 {
    if del > 0 && pos > at {
        pos = at.max(pos - del);
    }
    if ins > 0 && at < pos {
        pos += ins;
    }
    pos
}

impl BlockThread {
    fn go_through_splice(&mut self, at: i64, del: i64, ins: i64) {
        if self.start == 0 && self.end == 0 {
            return;
        }
        if del > 0 {
            for offset in [&mut self.start, &mut self.end] {
                if *offset > at {
                    *offset = at.max(*offset - del);
                }
            }
        }
        if ins > 0 {
            if at <= self.start {
                self.start += ins;
            }
            if at < self.end {
                self.end += ins;
            }
        }
    }
}

impl Sidecar {
    fn json(&self) -> String {
        golang::json(self).expect("a sidecar is JSON")
    }

    fn go_through(&mut self, ops: &[BlockOp], edit: &Edit) {
        let is_attributed = edit.author.kind != AuthorKind::User && !edit.id.is_empty();
        if is_attributed {
            self.edits.insert(edit.id.clone(), edit.clone());
        }
        let span = |block_id: &str, start: i64, len: usize| AttributionSpan {
            block_id: block_id.to_owned(),
            start,
            end: start + len as i64,
            edit_id: edit.id.clone(),
        };
        for op in ops {
            match op {
                BlockOp::Splice {
                    block_id,
                    at,
                    del,
                    ins,
                } => {
                    let (at, del, len) = (*at as i64, *del as i64, ins.len() as i64);
                    for span in self.spans.iter_mut().filter(|it| it.block_id == *block_id) {
                        span.start = offset_through_splice(span.start, at, del, len);
                        span.end = offset_through_splice(span.end, at, del, len);
                    }
                    if is_attributed && !ins.is_empty() {
                        self.spans.push(span(block_id, at, ins.len()));
                    }
                    let threads = self.threads.iter_mut();
                    for thread in threads.filter(|it| it.block_id == *block_id) {
                        thread.go_through_splice(at, del, len);
                    }
                }
                BlockOp::Delete { block_id, .. } => {
                    let threads = self.threads.iter_mut();
                    for thread in threads.filter(|it| it.block_id == *block_id) {
                        thread.block_id = String::new();
                        (thread.start, thread.end) = (0, 0);
                    }
                }
                BlockOp::Replace {
                    block_id, block, ..
                } if is_attributed => {
                    self.spans.push(span(block_id, 0, block.plain_text().len()));
                }
                _ => {}
            }
        }
    }
}

/// An open document that stays open while this is held.
pub struct Held {
    d: Arc<Daemon>,
    doc: Arc<BlockDoc>,
}

impl Deref for Held {
    type Target = BlockDoc;

    fn deref(&self) -> &BlockDoc {
        &self.doc
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut registry = self.d.open_documents.blocks.0.lock();
        if let Some(open) = registry.by_id.get_mut(&self.doc.id) {
            open.holds -= 1;
        }
        registry.remove_if_unused(&self.doc.id);
    }
}

impl Registry {
    fn remove_if_unused(&mut self, id: &str) {
        let open = self.by_id.get(id);
        let Some(open) = open.filter(|open| open.holds == 0 && open.members.is_empty()) else {
            return;
        };
        let key = (open.doc.profile_id.clone(), open.doc.backing().key());
        self.by_key.remove(&key);
        self.by_id.remove(id);
    }
}

impl BlockDocs {
    /// The id of the seed's document, when it is open.
    pub fn of_seed(&self, seed: &str) -> Option<String> {
        let registry = self.0.lock();
        let mut open = registry.by_id.values();
        let of_seed = open.find(|open| {
            matches!(&*open.doc.backing.lock(), DocBacking::Seed { seed_id, .. } if seed_id == seed)
        });
        of_seed.map(|open| open.doc.id.clone())
    }

    fn members(&self, id: &str) -> HashMap<String, Arc<WsClient>> {
        let registry = self.0.lock();
        let open = registry.by_id.get(id);
        open.map(|open| open.members.clone()).unwrap_or_default()
    }

    /// False for a client that left or shows another profile, which nothing would take out again.
    fn join(&self, id: &str, client_id: &str, client: &Arc<WsClient>) -> bool {
        let mut registry = self.0.lock();
        let Some(open) = registry.by_id.get_mut(id) else {
            return false;
        };
        let opening = Opening {
            client,
            profile_id: &open.doc.profile_id,
        };
        if opening.is_over() {
            return false;
        }
        open.members.insert(client_id.to_owned(), client.clone());
        true
    }

    fn is_member(&self, id: &str, client_id: &str, client: &Arc<WsClient>) -> bool {
        let registry = self.0.lock();
        let open = registry.by_id.get(id);
        let member = open.and_then(|open| open.members.get(client_id));
        member.is_some_and(|member| Arc::ptr_eq(member, client))
    }

    fn take_members(&self, id: &str) -> HashMap<String, Arc<WsClient>> {
        let mut registry = self.0.lock();
        let open = registry.by_id.get_mut(id);
        open.map(|open| std::mem::take(&mut open.members))
            .unwrap_or_default()
    }

    /// Whether nobody has the document open any more.
    fn leave(&self, id: &str, client_id: &str, client: &Arc<WsClient>) -> bool {
        let mut registry = self.0.lock();
        let Some(open) = registry.by_id.get_mut(id) else {
            return false;
        };
        let member = open.members.get(client_id);
        if member.is_some_and(|member| Arc::ptr_eq(member, client)) {
            open.members.remove(client_id);
        }
        open.members.is_empty()
    }

    /// Names the machine anew in the documents that are open from it.
    pub fn rekey_host(&self, old: &str, new: &str) {
        let mut registry = self.0.lock();
        let Registry { by_key, by_id } = &mut *registry;
        for (id, open) in by_id.iter() {
            let mut backing = open.doc.backing.lock();
            let old_key = backing.key();
            let Some(next) = backing.rehosted(old, new) else {
                continue;
            };
            *backing = next;
            let profile = &open.doc.profile_id;
            by_key.remove(&(profile.clone(), old_key));
            by_key.insert((profile.clone(), backing.key()), id.clone());
        }
    }
}

#[derive(Debug)]
pub enum BlockError {
    Missing(String),
    Failed(String),
}

impl std::fmt::Display for BlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlockError::Missing(display) => write!(f, "file does not exist: {display}"),
            BlockError::Failed(err) => f.write_str(err),
        }
    }
}

enum Reloaded {
    Loaded,
    Same,
    Changed(Before),
}

/// What the document was before its file changed.
struct Before {
    doc: Doc,
    stamp: String,
    is_raw: bool,
}

/// Ops that were applied, as each client that has the document open hears of them.
struct Committed<'a> {
    rev: i64,
    op_id: &'a str,
    stamp: &'a str,
    ops_json: &'a str,
    sidecar_json: &'a str,
    author: Option<&'a Author>,
}

impl Committed<'_> {
    fn message(&self, doc: &str, client: &str) -> DocBlockOpsMessage {
        DocBlockOpsMessage {
            doc: doc.to_owned(),
            client: client.to_owned(),
            rev: self.rev,
            op_id: self.op_id.to_owned(),
            stamp: self.stamp.to_owned(),
            ops_json: self.ops_json.to_owned(),
            sidecar_json: Some(self.sidecar_json.to_owned()),
            author: self.author.map(wire),
            ..DocBlockOpsMessage::default()
        }
    }
}

pub struct AgentOps {
    pub ops: Vec<BlockOp>,
    pub next: Doc,
    pub canonical: String,
    pub author: Author,
    pub note: String,
}

impl Daemon {
    pub fn hold_block_doc(self: &Arc<Self>, profile_id: &str, backing: &DocBacking) -> Held {
        let mut registry = self.open_documents.blocks.0.lock();
        let Registry { by_key, by_id } = &mut *registry;
        let key = (profile_id.to_owned(), backing.key());
        let id = by_key
            .entry(key)
            .or_insert_with(|| format!("bd-{}", &new_id()[..12]));
        let open = by_id.entry(id.clone()).or_insert_with(|| Open {
            doc: Arc::new(BlockDoc {
                id: id.clone(),
                profile_id: profile_id.to_owned(),
                backing: Mutex::new(backing.clone()),
                state: tokio::sync::Mutex::default(),
            }),
            holds: 0,
            members: HashMap::new(),
        });
        self.held(open)
    }

    fn held(self: &Arc<Self>, open: &mut Open) -> Held {
        open.holds += 1;
        Held {
            d: self.clone(),
            doc: open.doc.clone(),
        }
    }

    pub fn hold_existing_block_doc(self: &Arc<Self>, profile_id: &str, key: &str) -> Option<Held> {
        let mut registry = self.open_documents.blocks.0.lock();
        let key = (profile_id.to_owned(), key.to_owned());
        let id = registry.by_key.get(&key)?.clone();
        registry.by_id.get_mut(&id).map(|open| self.held(open))
    }

    fn hold_block_doc_by_id(self: &Arc<Self>, id: &str) -> Option<Held> {
        let mut registry = self.open_documents.blocks.0.lock();
        registry.by_id.get_mut(id).map(|open| self.held(open))
    }

    pub fn has_open_seed_block_doc(&self, profile_id: &str, seed_id: &str) -> bool {
        let key = (profile_id.to_owned(), format!("attn://seed/{seed_id}"));
        self.open_documents
            .blocks
            .0
            .lock()
            .by_key
            .contains_key(&key)
    }

    async fn reload_from_backing(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        doc: &BlockDoc,
        state: &mut BlockState,
    ) -> Result<Reloaded, BlockError> {
        let backing = doc.backing();
        let content = backing.read(self, ctx).await.map_err(BlockError::Failed)?;
        let content = content.ok_or_else(|| BlockError::Missing(backing.display()))?;
        let hash = notebook::hash(content.as_bytes());
        if state.loaded && state.file_hash == hash {
            return Ok(Reloaded::Same);
        }
        let (fallback, repaired_ids, stamp, read) = match attndoc::parse_tolerant(&content) {
            ParseOutcome::RawFallback { reason, .. } => {
                let stamp = attndoc::stamp_bytes(content.as_bytes());
                (Some(reason), 0, stamp, empty_doc())
            }
            ParseOutcome::Parsed { doc, repaired_ids } => {
                let stamp = attndoc::stamp(&doc).map_err(BlockError::Failed)?;
                (None, repaired_ids.len(), stamp, doc)
            }
        };
        let before = Before {
            doc: std::mem::replace(&mut state.doc, read),
            stamp: std::mem::replace(&mut state.stamp, stamp),
            is_raw: std::mem::replace(&mut state.fallback, fallback).is_some(),
        };
        state.repaired_ids = repaired_ids;
        state.file_hash = hash;
        if state.loaded {
            return Ok(Reloaded::Changed(before));
        }
        let store = self.store.for_profile(&doc.profile_id);
        if let Ok(Some(row)) = store.attndoc_sidecar(&backing.key()).await {
            state.rev = row.rev;
            if let Ok(sidecar) = gojson::parse(row.state.as_bytes()) {
                state.sidecar = sidecar;
            }
        }
        state.loaded = true;
        Ok(Reloaded::Loaded)
    }

    /// Reads the document again, and tells those that have it open what changed in its file.
    pub async fn reload_block_doc(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        doc: &BlockDoc,
        state: &mut BlockState,
    ) -> Result<(), BlockError> {
        let Reloaded::Changed(before) = self.reload_from_backing(ctx, doc, state).await? else {
            return Ok(());
        };
        let is_comparable = !before.is_raw
            && state.fallback.is_none()
            && before.doc.has_sync_conflict() == state.doc.has_sync_conflict();
        if is_comparable {
            if before.stamp == state.stamp {
                return Ok(());
            }
            let ops = attndoc::plan_doc_diff(&before.doc, &state.doc);
            if !ops.is_empty() && self.append_disk_ops(doc, state, &ops).await {
                return Ok(());
            }
        }
        self.save_next_rev(doc, state).await;
        let members = self.open_documents.blocks.members(&doc.id);
        self.refuse_block_doc(doc, members, CHANGED_ON_DISK);
        Ok(())
    }

    async fn append_disk_ops(
        self: &Arc<Self>,
        doc: &BlockDoc,
        state: &mut BlockState,
        ops: &[BlockOp],
    ) -> bool {
        let op_id = format!("disk-{}", &new_id()[..12]);
        let edit = Edit {
            id: op_id.clone(),
            activity: "File write".to_owned(),
            at: self.clock.wall().into(),
            ..Edit::default()
        };
        let appended = self.append_daemon_ops(doc, state, &op_id, ops, &edit).await;
        let Ok((rev, ops_json, sidecar_json)) = appended else {
            return false;
        };
        state.rev = rev;
        let committed = Committed {
            rev,
            op_id: &op_id,
            stamp: &state.stamp,
            ops_json: &ops_json,
            sidecar_json: &sidecar_json,
            author: Some(&edit.author),
        };
        self.send_block_ops(doc, &committed);
        true
    }

    /// The revision that the ops made, and the JSON of the ops and of the sidecar after them.
    async fn append_daemon_ops(
        &self,
        doc: &BlockDoc,
        state: &mut BlockState,
        op_id: &str,
        ops: &[BlockOp],
        edit: &Edit,
    ) -> Result<(i64, String, String), String> {
        state.sidecar.go_through(ops, edit);
        let author = golang::json(&edit.author).map_err(|err| err.to_string())?;
        let op = AttnDocSidecarOp {
            rev: state.rev + 1,
            op_id: op_id.to_owned(),
            client_id: DAEMON_CLIENT.to_owned(),
            ops: attndoc::encode_ops_json(ops),
            author,
            ..AttnDocSidecarOp::default()
        };
        self.append_block_op(doc, state, op).await
    }

    async fn append_block_op(
        &self,
        doc: &BlockDoc,
        state: &BlockState,
        op: AttnDocSidecarOp,
    ) -> Result<(i64, String, String), String> {
        let (rev, ops_json, sidecar_json) = (op.rev, op.ops.clone(), state.sidecar.json());
        let store = self.store.for_profile(&doc.profile_id);
        let key = doc.backing().key();
        let appended = store.append_attndoc_sidecar_op(&key, op, &sidecar_json);
        appended.await.map_err(|err| err.to_string())?;
        Ok((rev, ops_json, sidecar_json))
    }

    /// A revision that no op leads to, so that clients that are behind start over.
    async fn save_next_rev(&self, doc: &BlockDoc, state: &mut BlockState) {
        state.rev += 1;
        let _ = self.save_block_sidecar(doc, state).await;
    }

    async fn save_block_sidecar(
        &self,
        doc: &BlockDoc,
        state: &BlockState,
    ) -> Result<String, String> {
        let json = state.sidecar.json();
        let store = self.store.for_profile(&doc.profile_id);
        let key = doc.backing().key();
        let saved = store.save_attndoc_sidecar(&key, state.rev, &json).await;
        saved.map_err(|err| err.to_string())?;
        Ok(json)
    }

    fn send_block_ops(&self, doc: &BlockDoc, committed: &Committed) {
        for (client_id, member) in self.block_doc_audience(doc) {
            self.send_to_client(&member, &committed.message(&doc.id, &client_id));
        }
    }

    fn block_doc_audience(&self, doc: &BlockDoc) -> HashMap<String, Arc<WsClient>> {
        let mut members = self.open_documents.blocks.members(&doc.id);
        members.retain(|_, member| shows(member, &doc.profile_id));
        members
    }

    fn refuse_block_doc(
        &self,
        doc: &BlockDoc,
        members: HashMap<String, Arc<WsClient>>,
        reason: &str,
    ) {
        for (client_id, member) in members {
            let message = DocBlockRefusedMessage {
                doc: doc.id.clone(),
                client: client_id,
                error: reason.to_owned(),
                ..DocBlockRefusedMessage::default()
            };
            self.send_to_client(&member, &message);
        }
    }

    pub fn close_block_doc_members(&self, doc: &BlockDoc, reason: &str) {
        let members = self.open_documents.blocks.take_members(&doc.id);
        self.refuse_block_doc(doc, members, reason);
    }

    pub async fn reload_open_block_docs_for_path(self: &Arc<Self>, path: &str) {
        let clean = filepath::clean(path);
        let matched: Vec<Held> = {
            let mut registry = self.open_documents.blocks.0.lock();
            let open = registry.by_id.values_mut();
            open.filter(|open| {
                let backing = open.doc.backing.lock();
                backing.host().is_empty() && filepath::clean(&backing.path()) == clean
            })
            .map(|open| self.held(open))
            .collect()
        };
        for doc in matched {
            let mut state = doc.state.lock().await;
            let _ = self
                .reload_block_doc(self.life.ctx(), &doc, &mut state)
                .await;
        }
    }

    pub async fn drop_block_doc_client(self: &Arc<Self>, client: &Arc<WsClient>) {
        self.drop_block_docs_outside(client, "").await;
    }

    /// Closes for the client the documents of every profile but this one.
    pub async fn drop_block_docs_outside(self: &Arc<Self>, client: &Arc<WsClient>, keep: &str) {
        let mut left_seeds = Vec::new();
        {
            let mut registry = self.open_documents.blocks.0.lock();
            let mut left = Vec::new();
            for (id, open) in &mut registry.by_id {
                let members = open.members.len();
                if !keep.is_empty() && open.doc.profile_id == keep || members == 0 {
                    continue;
                }
                open.members
                    .retain(|_, member| !Arc::ptr_eq(member, client));
                if open.members.is_empty() {
                    left.push(id.clone());
                    if let DocBacking::Seed { seed_id, .. } = open.doc.backing() {
                        left_seeds.push(seed_id);
                    }
                }
            }
            for id in left {
                registry.remove_if_unused(&id);
            }
        }
        for seed_id in left_seeds {
            self.garden.inline_edits.close(&seed_id);
        }
    }

    pub async fn doc_block_open(self: Arc<Self>, from: From<Self>, msg: DocBlockOpenMessage) {
        let opening = format!("{}:{}", pausepoints::DOC_BLOCK_OPENING, asked_seed(&msg));
        pausepoint::at(&opening).await;
        let (client, profile_id) = (from.client, from.profile);
        let request_id = msg.request_id.clone();
        if let Err(err) = self.open_block_doc(&client, &profile_id, msg).await {
            let refusal = DocBlockSnapshotMessage {
                request_id,
                error: Some(err),
                ..DocBlockSnapshotMessage::default()
            };
            self.send_to_client(&client, &refusal);
        }
    }

    async fn asked_block_backing(
        self: &Arc<Self>,
        client: &WsClient,
        profile_id: &str,
        msg: &DocBlockOpenMessage,
    ) -> Result<DocBacking, String> {
        let path = msg.path.trim();
        let seed_id = asked_seed(msg);
        if !seed_id.is_empty() {
            let seed = self.read_seed(seed_id).await.ok();
            let seed = seed.filter(|(seed, _)| seed.profile_id == profile_id);
            let (seed, _) = seed.ok_or_else(|| format!("seed {seed_id} not found"))?;
            return Ok(DocBacking::Seed {
                profile_id: profile_id.to_owned(),
                seed_id: seed.id,
                author: Some(Actor::USER),
            });
        }
        let host = msg.host.as_deref().unwrap_or_default().trim();
        let trusted = client.is_trusted();
        if !trusted && (!host.is_empty() || filepath::is_abs(path)) {
            return Err(APP_ONLY.to_owned());
        }
        let backing = self.resolve_doc_backing(profile_id, host, path, "").await?;
        if !attndoc::is_attndoc_path(&backing.path()) {
            return Err(format!("{} is not an .attndoc file", backing.display()));
        }
        if !trusted && !backing.is_notebook() {
            return Err(APP_ONLY.to_owned());
        }
        Ok(backing)
    }

    async fn open_block_doc(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile_id: &str,
        msg: DocBlockOpenMessage,
    ) -> Result<(), String> {
        let backing = self.asked_block_backing(client, profile_id, &msg).await?;
        let doc = self.hold_block_doc(profile_id, &backing);
        let mut state = doc.state.lock().await;
        let loaded = self
            .reload_block_doc(self.life.ctx(), &doc, &mut state)
            .await;
        loaded.map_err(|err| err.to_string())?;
        let client_id = format!("c-{}", &new_id()[..12]);
        if !self.open_documents.blocks.join(&doc.id, &client_id, client) {
            return Err(LEFT_PROFILE.to_owned());
        }
        let mut snapshot = DocBlockSnapshotMessage {
            request_id: msg.request_id,
            success: true,
            doc: Some(doc.id.clone()),
            path: Some(doc.backing().display()),
            client: Some(client_id),
            rev: Some(state.rev),
            stamp: Some(state.stamp.clone()),
            sidecar_json: Some(state.sidecar.json()),
            ..DocBlockSnapshotMessage::default()
        };
        if let Some(reason) = state.fallback {
            snapshot.raw_fallback = Some(true);
            snapshot.fallback_reason = Some(reason.as_str().to_owned());
        } else {
            snapshot.doc_json = attndoc::marshal_canonical(&state.doc).ok();
            snapshot.repaired_ids = (state.repaired_ids > 0).then_some(state.repaired_ids as i64);
            snapshot.sync_conflict = state.doc.has_sync_conflict().then_some(true);
        }
        let store = self.store.for_profile(profile_id);
        let key = doc.backing().key();
        let pending = msg.pending_op_id.as_deref().unwrap_or_default().trim();
        if !pending.is_empty() {
            let found = store.find_attndoc_sidecar_op(&key, pending).await;
            snapshot.pending_op_applied = found.ok().map(|found| found.is_some());
        }
        let since = msg.since_rev.filter(|since| (0..state.rev).contains(since));
        if let Some(since) = since.filter(|_| state.fallback.is_none()) {
            let rows = store.attndoc_sidecar_ops_since(&key, since).await;
            snapshot.since_ops = rows
                .ok()
                .filter(|rows| follow_without_gap(rows, since, state.rev))
                .map(|rows| rows.into_iter().map(committed_op).collect());
        }
        self.send_to_client(client, &snapshot);
        Ok(())
    }

    pub async fn doc_block_close(self: Arc<Self>, from: From<Self>, msg: DocBlockCloseMessage) {
        pausepoint::at(pausepoints::DOC_BLOCK_CLOSING).await;
        let Some(doc) = self.hold_block_doc_by_id(&msg.doc) else {
            return;
        };
        let blocks = &self.open_documents.blocks;
        if !blocks.leave(&doc.id, &msg.client, &from.client) {
            return;
        }
        if let DocBacking::Seed { seed_id, .. } = doc.backing() {
            self.garden.inline_edits.close(&seed_id);
        }
    }

    fn hold_member_block_doc(self: &Arc<Self>, id: &str) -> Result<Held, String> {
        self.hold_block_doc_by_id(id)
            .ok_or_else(|| NOT_OPEN.to_owned())
    }

    fn require_member(
        &self,
        doc: &BlockDoc,
        client_id: &str,
        client: &Arc<WsClient>,
    ) -> Result<(), String> {
        let blocks = &self.open_documents.blocks;
        if blocks.is_member(&doc.id, client_id, client) && shows(client, &doc.profile_id) {
            Ok(())
        } else {
            Err(NOT_OPENED.to_owned())
        }
    }

    pub async fn doc_block_op(self: Arc<Self>, from: From<Self>, msg: DocBlockOpMessage) {
        let client = from.client;
        if let Err(err) = self.receive_block_op(&client, &msg).await {
            let refusal = DocBlockRefusedMessage {
                doc: msg.doc,
                client: msg.client,
                op_id: Some(msg.op_id),
                error: err,
                ..DocBlockRefusedMessage::default()
            };
            self.send_to_client(&client, &refusal);
        }
    }

    async fn receive_block_op(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        msg: &DocBlockOpMessage,
    ) -> Result<(), String> {
        let doc = self.hold_member_block_doc(&msg.doc)?;
        let ops = attndoc::decode_ops_json(&msg.ops_json)
            .map_err(|err| format!("invalid ops_json: {err}"))?;
        let mut state = doc.state.lock().await;
        self.require_member(&doc, &msg.client, client)?;
        if state.fallback.is_some() {
            return Err("cannot apply block ops while document is in raw fallback mode".to_owned());
        }
        let store = self.store.for_profile(&doc.profile_id);
        let key = doc.backing().key();
        if let Ok(Some(existing)) = store.find_attndoc_sidecar_op(&key, &msg.op_id).await {
            let committed = Committed {
                rev: existing.rev,
                op_id: &existing.op_id,
                stamp: &state.stamp,
                ops_json: &existing.ops,
                sidecar_json: &state.sidecar.json(),
                author: None,
            };
            self.send_to_client(client, &committed.message(&doc.id, &msg.client));
            return Ok(());
        }
        let (base, rev) = (msg.base_rev, state.rev);
        if !(0..=rev).contains(&base) {
            return Err(format!("base_rev {base} out of range for rev {rev}"));
        }
        let mut transformed = ops;
        if base < rev {
            let prior = store.attndoc_sidecar_ops_since(&key, base).await;
            let prior = prior.map_err(|err| err.to_string())?;
            if prior.len() as i64 != rev - base {
                return Err(format!(
                    "base_rev {base} is too old to transform against rev {rev}; reopen document to resync"
                ));
            }
            for (row, wanted) in prior.iter().zip(base + 1..) {
                if row.rev != wanted {
                    return Err(format!(
                        "op history gap at rev {wanted} (got {}); reopen document to resync",
                        row.rev
                    ));
                }
                let theirs = attndoc::decode_ops_json(&row.ops).map_err(|err| err.to_string())?;
                transformed = attndoc::transform_ops(&transformed, &theirs, false);
            }
        }
        let (next, committed) =
            attndoc::apply_ops(&state.doc, &transformed).map_err(|err| err.to_string())?;
        let raw = attndoc::marshal_canonical(&next)?;
        let hash = self
            .write_block_doc(self.life.ctx(), &doc.backing(), &raw, &state.file_hash)
            .await;
        let hash = hash?.ok_or(CHANGED_ON_DISK)?;
        state.sidecar.go_through(&committed, &Edit::by_user());
        let op = AttnDocSidecarOp {
            rev: rev + 1,
            op_id: msg.op_id.clone(),
            client_id: msg.client.clone(),
            ops: attndoc::encode_ops_json(&committed),
            ..AttnDocSidecarOp::default()
        };
        let (rev, ops_json, sidecar_json) = self.append_block_op(&doc, &state, op).await?;
        state.commit(next, hash, attndoc::stamp_bytes(raw.as_bytes()), rev);
        let committed = Committed {
            rev,
            op_id: &msg.op_id,
            stamp: &state.stamp,
            ops_json: &ops_json,
            sidecar_json: &sidecar_json,
            author: None,
        };
        self.send_block_ops(&doc, &committed);
        Ok(())
    }

    /// The hash of what was written, or nothing when the file is another than this hash says.
    async fn write_block_doc(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        backing: &DocBacking,
        raw: &str,
        base_hash: &str,
    ) -> Result<Option<String>, String> {
        let DocWrite::Written { hash, version } = backing.write(self, ctx, raw, base_hash).await?
        else {
            return Ok(None);
        };
        backing.after_write(self, raw, &hash, version).await;
        backing.notify_changed(self).await;
        Ok(Some(hash))
    }

    pub async fn doc_block_comment(self: Arc<Self>, from: From<Self>, msg: DocBlockCommentMessage) {
        let (client, request_id) = (from.client, msg.request_id.clone());
        let commented = self.comment_on_block(&client, msg).await;
        self.answer_block_thread(&client, request_id, commented);
    }

    pub async fn doc_block_reply(self: Arc<Self>, from: From<Self>, msg: DocBlockReplyMessage) {
        let (client, request_id) = (from.client, msg.request_id.clone());
        let replied = self.reply_on_block(&client, msg).await;
        self.answer_block_thread(&client, request_id, replied);
    }

    fn answer_block_thread(
        &self,
        client: &Arc<WsClient>,
        request_id: String,
        changed: Result<(String, String), String>,
    ) {
        let answer = DocBlockThreadResultMessage {
            request_id,
            ok: changed.is_ok(),
            ..DocBlockThreadResultMessage::default()
        };
        let answer = match changed {
            Ok((thread_id, sidecar_json)) => DocBlockThreadResultMessage {
                thread_id: Some(thread_id),
                sidecar_json: Some(sidecar_json),
                ..answer
            },
            Err(err) => DocBlockThreadResultMessage {
                error: Some(err),
                ..answer
            },
        };
        self.send_to_client(client, &answer);
    }

    fn user_message(&self, text: &str) -> ThreadMessage {
        ThreadMessage {
            id: new_id(),
            author: Edit::by_user().author,
            text: text.to_owned(),
            created_at: self.clock.wall().into(),
            pending: false,
        }
    }

    /// The thread's id, and the sidecar that holds it.
    async fn comment_on_block(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        msg: DocBlockCommentMessage,
    ) -> Result<(String, String), String> {
        let doc = self.hold_member_block_doc(&msg.doc)?;
        let text = msg.text.trim();
        if text.is_empty() {
            return Err("comment text is required".to_owned());
        }
        let kind = to_lower(msg.kind.as_deref().unwrap_or_default().trim());
        let mut state = doc.state.lock().await;
        self.require_member(&doc, &msg.client, client)?;
        let id = new_thread_id();
        state.sidecar.threads.push(BlockThread {
            id: id.clone(),
            block_id: msg.block_id.unwrap_or_default(),
            start: msg.start.unwrap_or_default(),
            end: msg.end.unwrap_or_default(),
            quoted_text: msg.quote.unwrap_or_default(),
            kind: match kind.is_empty() {
                true => "comment".to_owned(),
                false => kind,
            },
            resolved: false,
            messages: vec![self.user_message(text)],
        });
        let sidecar_json = self.save_block_sidecar(&doc, &state).await?;
        Ok((id, sidecar_json))
    }

    async fn reply_on_block(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        msg: DocBlockReplyMessage,
    ) -> Result<(String, String), String> {
        let doc = self.hold_member_block_doc(&msg.doc)?;
        let text = msg.text.trim();
        if text.is_empty() {
            return Err("reply text is required".to_owned());
        }
        let mut state = doc.state.lock().await;
        self.require_member(&doc, &msg.client, client)?;
        let mut threads = state.sidecar.threads.iter_mut();
        let thread = threads
            .find(|thread| thread.id == msg.thread_id)
            .ok_or_else(|| format!("thread {} not found", msg.thread_id))?;
        thread.messages.push(self.user_message(text));
        thread.resolved |= msg.resolve.unwrap_or_default();
        let sidecar_json = self.save_block_sidecar(&doc, &state).await?;
        Ok((msg.thread_id, sidecar_json))
    }

    /// Writes what an agent changed and tells those that have the document open. Nothing when the file is another than the one
    /// that the change was made on.
    pub async fn commit_agent_ops(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        doc: &BlockDoc,
        state: &mut BlockState,
        change: AgentOps,
    ) -> Result<Option<String>, String> {
        let backing = doc.backing();
        let written = self.write_block_doc(ctx, &backing, &change.canonical, &state.file_hash);
        let Some(hash) = written.await? else {
            return Ok(None);
        };
        let ids = (agent_op_id(), format!("e-{}", &new_id()[..8]));
        self.append_agent_ops(doc, state, ids, change, hash.clone())
            .await?;
        Ok(Some(hash))
    }

    async fn append_agent_ops(
        self: &Arc<Self>,
        doc: &BlockDoc,
        state: &mut BlockState,
        (op_id, edit_id): (String, String),
        change: AgentOps,
        hash: String,
    ) -> Result<(), String> {
        let edit = Edit {
            id: edit_id,
            author: change.author,
            activity: match change.note.is_empty() {
                true => AGENT_EDIT_ACTIVITY.to_owned(),
                false => change.note,
            },
            at: self.clock.wall().into(),
            ..Edit::default()
        };
        let appended = self.append_daemon_ops(doc, state, &op_id, &change.ops, &edit);
        let (rev, ops_json, sidecar_json) = appended.await?;
        let stamp = attndoc::stamp_bytes(change.canonical.as_bytes());
        state.commit(change.next, hash, stamp, rev);
        let committed = Committed {
            rev,
            op_id: &op_id,
            stamp: &state.stamp,
            ops_json: &ops_json,
            sidecar_json: &sidecar_json,
            author: Some(&edit.author),
        };
        self.send_block_ops(doc, &committed);
        Ok(())
    }

    /// Brings the open body of a seed to what the garden committed: by the ops when they were made on what is open, else by
    /// reading it again. An empty hash says that nobody knows what they were made on.
    pub async fn sync_open_seed_block_doc(
        self: &Arc<Self>,
        profile_id: &str,
        seed_id: &str,
        made_on_hash: &str,
        ops: Vec<BlockOp>,
        next: Doc,
        by: (Author, String),
    ) {
        let key = format!("attn://seed/{seed_id}");
        let Some(doc) = self.hold_existing_block_doc(profile_id, &key) else {
            return;
        };
        let Ok(canonical) = attndoc::marshal_canonical(&next) else {
            return;
        };
        let mut state = doc.state.lock().await;
        let hash = notebook::hash(canonical.as_bytes());
        if state.file_hash == hash {
            return;
        }
        let is_known = made_on_hash.is_empty() || state.file_hash == made_on_hash;
        if is_known && !ops.is_empty() {
            let (author, note) = by;
            let change = AgentOps {
                ops,
                next,
                canonical,
                author,
                note,
            };
            let id = agent_op_id();
            let ids = (id.clone(), id);
            let appended = self.append_agent_ops(&doc, &mut state, ids, change, hash);
            if appended.await.is_ok() {
                return;
            }
        }
        let _ = self
            .reload_from_backing(self.life.ctx(), &doc, &mut state)
            .await;
        self.save_next_rev(&doc, &mut state).await;
        self.refuse_block_doc(&doc, self.block_doc_audience(&doc), "resync");
    }
}

/// The seed whose body the message asks to open, or empty when it asks for a file.
pub fn asked_seed(msg: &DocBlockOpenMessage) -> &str {
    let seed_id = msg.seed_id.as_deref().unwrap_or_default().trim();
    if seed_id.is_empty() {
        let named = msg.path.trim().strip_prefix("seed:");
        return named.unwrap_or_default().trim();
    }
    seed_id
}

fn agent_op_id() -> String {
    format!("cli-{}", &new_id()[..12])
}

fn follow_without_gap(rows: &[AttnDocSidecarOp], since: i64, rev: i64) -> bool {
    rows.iter().map(|row| row.rev).eq(since + 1..=rev)
}

fn committed_op(row: AttnDocSidecarOp) -> DocBlockCommittedOp {
    DocBlockCommittedOp {
        rev: row.rev,
        op_id: row.op_id,
        ops_json: row.ops,
    }
}

impl Daemon {
    pub fn refuse_doc_block_open(
        &self,
        client: &Arc<WsClient>,
        m: &DocBlockOpenMessage,
        refusal: &Refusal,
    ) {
        let answer = DocBlockSnapshotMessage {
            request_id: m.request_id.clone(),
            error: Some(refusal.reason().to_owned()),
            ..DocBlockSnapshotMessage::default()
        };
        self.send_to_client(client, &answer);
    }
}
