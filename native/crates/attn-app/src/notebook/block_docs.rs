use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{
    DocBlockCommittedOp, DocBlockOpenMessage, DocBlockOpsMessage, DocBlockRefusedMessage,
    DocBlockSnapshotMessage,
};
use rune::Tx;

use super::model::{Draft, Site, Surface, SurfaceId};
use crate::State;
use crate::attndoc::Doc;
use crate::attndoc::leaving::{self, close_remote};
use crate::attndoc::ot::BlockOp;
use crate::attndoc::session::{BlockOtSession, OnOpsOutcome};
use crate::sync_queue::RefusalOutcome;

#[derive(Default)]
pub(crate) struct BlockDocs {
    sessions: BTreeMap<SurfaceId, BlockOtSession>,
    attaching: BTreeMap<SurfaceId, u64>,
    reconnect_wanted: BTreeSet<SurfaceId>,
    after_sync: BTreeMap<SurfaceId, super::io::Then>,
    attach_gen: u64,
}

impl BlockDocs {
    pub(crate) fn is_idle(&self) -> bool {
        self.sessions.is_empty()
            && self.attaching.is_empty()
            && self.reconnect_wanted.is_empty()
            && self.after_sync.is_empty()
    }
}

pub(crate) fn attach(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some((load, path, host, shown)) = state.notebook.surface(id).and_then(|s| {
        let open = s.open()?;
        let Draft::AttnDoc(ed) = &open.draft else {
            return None;
        };
        let (path, host) = match &open.home.site {
            Site::Notebook(_) => (open.path.clone(), None),
            Site::Folder(root) => (super::model::join_posix(root, &open.path), None),
            Site::Tile { host, root } => (super::model::join_posix(root, &open.path), host.clone()),
        };
        Some((s.load, path, host, ed.doc.clone()))
    }) else {
        detach(state, id);
        return;
    };
    if !has_session(state, id) && saves_first(state, id, tx) {
        return;
    }

    state.notebook.block_docs.reconnect_wanted.remove(id);
    let sess = state
        .notebook
        .block_docs
        .sessions
        .entry(id.clone())
        .or_insert_with(|| BlockOtSession::detached(shown));
    let stale = sess.mark_detached();
    let since_rev = sess.since_rev();
    let pending_op_id = sess.pending_op_id().map(str::to_owned);
    if let Some((doc_id, client_id)) = stale {
        close_remote(state, doc_id, client_id);
    }
    set_block_ot(state, id, false);

    state.notebook.block_docs.attach_gen += 1;
    let attach_gen = state.notebook.block_docs.attach_gen;
    state
        .notebook
        .block_docs
        .attaching
        .insert(id.clone(), attach_gen);

    let sid = id.clone();
    state.ask(
        move |request_id| DocBlockOpenMessage {
            path,
            host,
            request_id: Some(request_id),
            since_rev,
            pending_op_id,
            ..DocBlockOpenMessage::new()
        },
        move |state, answer, tx| {
            let snap = answer
                .outcome()
                .ok()
                .and_then(|reply| reply.parse::<DocBlockSnapshotMessage>());
            let opened = snap
                .as_ref()
                .filter(|s| s.success)
                .and_then(|s| Some((s.doc.clone()?, s.client.clone()?)));
            let superseded = state.notebook.block_docs.attaching.get(&sid) != Some(&attach_gen);
            if superseded {
                if let Some((doc_id, client_id)) = opened {
                    close_remote(state, doc_id, client_id);
                }
                return;
            }
            state.notebook.block_docs.attaching.remove(&sid);
            let surface_is_current = state.notebook.surface(&sid).is_some_and(|s| s.load == load);
            let (Some(snap), Some((doc_id, client_id)), true) = (snap, opened, surface_is_current)
            else {
                if state.facts.connection == attn_client::Connection::Connected {
                    fall_back_to_file(state, &sid, tx);
                }
                return;
            };
            let parsed = (snap.raw_fallback != Some(true))
                .then_some(snap.doc_json.as_deref())
                .flatten()
                .and_then(|raw| match crate::attndoc::parse_tolerant(raw) {
                    crate::attndoc::ParseOutcome::Parsed { doc, .. } => Some(doc),
                    crate::attndoc::ParseOutcome::RawFallback { .. } => None,
                });
            let Some(parsed) = parsed else {
                close_remote(state, doc_id, client_id);
                fall_back_to_file(state, &sid, tx);
                return;
            };
            adopt_snapshot(
                state,
                &sid,
                doc_id,
                client_id,
                snap.rev.unwrap_or(0),
                parsed,
                snap.pending_op_applied,
                snap.since_ops.as_deref(),
                snap.sync_conflict == Some(true),
            );
        },
        tx,
    );
}

fn saves_first(state: &mut State, id: &SurfaceId, tx: &mut Tx) -> bool {
    let Some(open) = state.notebook.surface(id).and_then(Surface::open) else {
        return false;
    };
    if open.save.writing.is_some() || open.save.conflict.is_some() {
        return true;
    }
    let dirty = open.dirty();
    if dirty {
        super::io::write(state, super::io::Place::Surface(id.clone()), None, tx);
    }
    dirty
}

pub(crate) fn attach_once_saved(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let saved = state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .is_some_and(|open| matches!(open.draft, Draft::AttnDoc(_)) && !open.dirty());
    if saved && !has_session(state, id) {
        attach(state, id, tx);
    }
}

#[allow(clippy::too_many_arguments)]
fn adopt_snapshot(
    state: &mut State,
    id: &SurfaceId,
    doc_id: String,
    client_id: String,
    rev: i64,
    snapshot: Doc,
    pending_op_applied: Option<bool>,
    since_ops: Option<&[DocBlockCommittedOp]>,
    sync_conflict: bool,
) {
    let sess = state
        .notebook
        .block_docs
        .sessions
        .entry(id.clone())
        .or_insert_with(|| BlockOtSession::detached(snapshot.clone()));
    let doc = sess.adopt_snapshot(
        doc_id,
        client_id,
        rev,
        snapshot,
        pending_op_applied,
        since_ops,
    );
    let settled = sess.is_synced();

    if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut)
        && let Draft::AttnDoc(ed) = &mut open.draft
    {
        let has_conflict = sync_conflict || doc.has_sync_conflict();
        if ed.doc != doc {
            ed.follow_doc(doc);
        }
        if settled {
            open.disk = ed.to_canonical_json();
            open.clean_rev = ed.edit_rev;
            open.save.error = None;
        }
        open.block_ot = true;
        open.sync_conflict = has_conflict;
        open.edited_at = None;
    }
    flush_session(state, id);
}

fn fall_back_to_file(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    detach(state, id);
    let dirty = state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .is_some_and(super::model::Open::dirty);
    if dirty {
        super::edited(state, id, tx);
    }
}

pub(crate) fn abandon_open(state: &mut State, id: &SurfaceId) {
    if state.notebook.block_docs.attaching.contains_key(id) {
        detach(state, id);
    }
}

pub(crate) fn detach(state: &mut State, id: &SurfaceId) {
    state.notebook.block_docs.attaching.remove(id);
    state.notebook.block_docs.reconnect_wanted.remove(id);
    state.notebook.block_docs.after_sync.remove(id);
    let Some(sess) = state.notebook.block_docs.sessions.remove(id) else {
        return set_block_ot(state, id, false);
    };
    let label = state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .map(|open| open.path.clone())
        .unwrap_or_default();
    let waits = leaving::close_once_answered(state, label, sess);
    if !waits {
        set_block_ot(state, id, false);
    }
}

pub(crate) fn has_pending_ops(state: &State, id: &SurfaceId) -> bool {
    state
        .notebook
        .block_docs
        .sessions
        .get(id)
        .is_some_and(BlockOtSession::has_pending)
}

pub(crate) fn when_synced(
    state: &mut State,
    id: &SurfaceId,
    tx: &mut Tx,
    then: impl FnOnce(&mut State, &mut Tx) + 'static,
) {
    flush_session(state, id);
    if !has_pending_ops(state, id) {
        then(state, tx);
        return;
    }
    state
        .notebook
        .block_docs
        .after_sync
        .insert(id.clone(), Box::new(then));
}

pub(crate) fn disconnected(state: &mut State) {
    let bd = &mut state.notebook.block_docs;
    let away: Vec<SurfaceId> = bd
        .sessions
        .keys()
        .chain(bd.attaching.keys())
        .cloned()
        .collect();
    bd.reconnect_wanted.extend(away.iter().cloned());
    for sess in bd.sessions.values_mut() {
        let _ = sess.mark_detached();
    }
    bd.attaching.clear();
    for id in &away {
        set_block_ot(state, id, false);
    }
}

fn set_block_ot(state: &mut State, id: &SurfaceId, on: bool) {
    if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut) {
        open.block_ot = on;
    }
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    if state.facts.connection != attn_client::Connection::Connected
        || state.notebook.block_docs.reconnect_wanted.is_empty()
    {
        return;
    }
    let pending: Vec<SurfaceId> = std::mem::take(&mut state.notebook.block_docs.reconnect_wanted)
        .into_iter()
        .collect();
    for sid in pending {
        if state
            .notebook
            .surface(&sid)
            .and_then(Surface::open)
            .is_some_and(|o| matches!(o.draft, Draft::AttnDoc(_)))
        {
            attach(state, &sid, tx);
        }
    }
}

pub(crate) fn has_session(state: &State, id: &SurfaceId) -> bool {
    state.notebook.block_docs.sessions.contains_key(id)
}

pub(crate) fn push_ops(state: &mut State, id: &SurfaceId, ops: Vec<BlockOp>) -> bool {
    if ops.is_empty() {
        return has_session(state, id);
    }
    let Some(sess) = state.notebook.block_docs.sessions.get_mut(id) else {
        return false;
    };
    sess.push_ops(ops);
    flush_session(state, id);
    true
}

fn flush_session(state: &mut State, id: &SurfaceId) {
    let Some(msg) = state
        .notebook
        .block_docs
        .sessions
        .get_mut(id)
        .and_then(BlockOtSession::next_message)
    else {
        return;
    };
    let _ = state.daemon.send(&msg);
}

pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    if reply.request_id != attn_client::LIVE_DOC_ID {
        return false;
    }
    match reply.event.as_str() {
        "doc_block_ops" => {
            let Some(msg) = reply.parse::<DocBlockOpsMessage>() else {
                return false;
            };
            on_ops(state, msg, tx)
        }
        "doc_block_refused" => {
            let Some(msg) = reply.parse::<DocBlockRefusedMessage>() else {
                return false;
            };
            on_refused(state, msg, tx)
        }
        _ => false,
    }
}

fn attached_session(state: &State, doc: &str, client: &str) -> Option<SurfaceId> {
    state
        .notebook
        .block_docs
        .sessions
        .iter()
        .find(|(_, s)| s.matches(doc, client))
        .map(|(id, _)| id.clone())
}

fn on_ops(state: &mut State, msg: DocBlockOpsMessage, tx: &mut Tx) -> bool {
    let Some(sid) = attached_session(state, &msg.doc, &msg.client) else {
        return false;
    };

    let outcome = match state.notebook.block_docs.sessions.get_mut(&sid) {
        Some(sess) => sess.on_ops(&msg),
        None => return true,
    };

    let (is_ack, apply_to_view, settled) = match outcome {
        OnOpsOutcome::Ignore => return true,
        OnOpsOutcome::NeedsReattach => {
            attach(state, &sid, tx);
            return true;
        }
        OnOpsOutcome::Acked { settled } => (true, Vec::new(), settled),
        OnOpsOutcome::Remote {
            apply_to_view,
            settled,
        } => (false, apply_to_view, settled),
    };

    let mut needs_reattach = false;
    if let Some(open) = state.notebook.surface_mut(&sid).and_then(Surface::open_mut)
        && let Draft::AttnDoc(ed) = &mut open.draft
    {
        if !apply_to_view.is_empty() && ed.apply_remote_ops(&apply_to_view).is_err() {
            needs_reattach = true;
        }
        if !needs_reattach && is_ack {
            open.save.error = None;
        }
        if !needs_reattach && settled {
            open.disk = ed.to_canonical_json();
            open.clean_rev = ed.edit_rev;
        }
    }

    if needs_reattach {
        attach(state, &sid, tx);
        return true;
    }

    if is_ack {
        flush_session(state, &sid);
    }
    if !has_pending_ops(state, &sid)
        && let Some(then) = state.notebook.block_docs.after_sync.remove(&sid)
    {
        then(state, tx);
    }
    true
}

fn on_refused(state: &mut State, msg: DocBlockRefusedMessage, tx: &mut Tx) -> bool {
    let Some(sid) = attached_session(state, &msg.doc, &msg.client) else {
        return false;
    };
    let outcome = state
        .notebook
        .block_docs
        .sessions
        .get_mut(&sid)
        .and_then(|sess| sess.on_refused(&msg));
    match outcome {
        Some(RefusalOutcome::Retry) => attach(state, &sid, tx),
        Some(RefusalOutcome::Halted) => {
            state.notebook.block_docs.after_sync.remove(&sid);
            if let Some(open) = state.notebook.surface_mut(&sid).and_then(Surface::open_mut) {
                open.save.error = Some(format!(
                    "Could not keep your edit of {}: {}",
                    open.path, msg.error
                ));
            }
            state.notebook.revision += 1;
        }
        None => {}
    }
    true
}
