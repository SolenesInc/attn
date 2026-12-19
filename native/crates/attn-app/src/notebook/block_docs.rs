use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{
    DocBlockCloseMessage, DocBlockOpMessage, DocBlockOpenMessage, DocBlockOpsMessage,
    DocBlockRefusedMessage, DocBlockSnapshotMessage,
};
use rune::Tx;

use super::model::{Draft, Home, Surface, SurfaceId};
use crate::State;
use crate::attndoc::Doc;
use crate::attndoc::ot::{self, BlockOp};

#[derive(Default)]
pub(crate) struct BlockDocs {
    sessions: BTreeMap<SurfaceId, Session>,
    attaching: BTreeMap<SurfaceId, u64>,
    reconnect_wanted: BTreeSet<SurfaceId>,
    after_sync: BTreeMap<SurfaceId, super::io::Then>,
    attach_gen: u64,
    next_op: u64,
}

struct Session {
    doc_id: String,
    client_id: String,
    attached: bool,
    rev: i64,
    confirmed: Doc,
    in_flight: Option<(String, Vec<BlockOp>)>,
    queued: Vec<BlockOp>,
    replayed: bool,
}

pub(crate) fn attach(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some((load, path, host)) = state.notebook.surface(id).and_then(|s| {
        let open = s.open()?;
        if !matches!(open.draft, Draft::AttnDoc(_)) {
            return None;
        }
        let (path, host) = match &open.home {
            Home::Notebook(_) => (open.path.clone(), None),
            Home::Folder(root) => (super::model::join_posix(root, &open.path), None),
            Home::Tile { host, root } => (super::model::join_posix(root, &open.path), host.clone()),
        };
        Some((s.load, path, host))
    }) else {
        detach(state, id);
        return;
    };

    state.notebook.block_docs.reconnect_wanted.remove(id);
    let stale = state
        .notebook
        .block_docs
        .sessions
        .get_mut(id)
        .filter(|sess| sess.attached)
        .map(|sess| {
            sess.attached = false;
            (sess.doc_id.clone(), sess.client_id.clone())
        });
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
                snap.linked_source_path,
                snap.linked_source_host,
                snap.sync_conflict == Some(true),
            );
        },
        tx,
    );
}

#[allow(clippy::too_many_arguments)]
fn adopt_snapshot(
    state: &mut State,
    id: &SurfaceId,
    doc_id: String,
    client_id: String,
    rev: i64,
    snapshot: Doc,
    linked_source_path: Option<String>,
    linked_source_host: Option<String>,
    sync_conflict: bool,
) {
    let sess = state
        .notebook
        .block_docs
        .sessions
        .entry(id.clone())
        .or_insert_with(|| Session {
            doc_id: String::new(),
            client_id: String::new(),
            attached: false,
            rev: 0,
            confirmed: snapshot.clone(),
            in_flight: None,
            queued: Vec::new(),
            replayed: false,
        });
    let in_flight = sess.in_flight.take().map(|(_, ops)| ops);
    let queued = std::mem::take(&mut sess.queued);
    let (doc, kept) = ot::replay_unconfirmed(&sess.confirmed, &snapshot, in_flight, queued);
    sess.confirmed = snapshot;
    sess.doc_id = doc_id;
    sess.client_id = client_id;
    sess.rev = rev;
    sess.attached = true;
    sess.replayed = !kept.is_empty();
    sess.queued = kept;

    if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut)
        && let Draft::AttnDoc(ed) = &mut open.draft
    {
        let has_conflict = sync_conflict || doc.has_sync_conflict();
        if ed.doc != doc {
            ed.follow_doc(doc);
        }
        open.disk = ed.to_canonical_json();
        open.clean_rev = ed.edit_rev;
        open.block_ot = true;
        open.linked_source_path = linked_source_path.filter(|s| !s.is_empty());
        open.linked_source_host = linked_source_host.filter(|s| !s.is_empty());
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

fn close_remote(state: &mut State, doc_id: String, client_id: String) {
    let _ = state.daemon.send(&DocBlockCloseMessage {
        doc: doc_id,
        client: client_id,
        ..DocBlockCloseMessage::new()
    });
}

pub(crate) fn detach(state: &mut State, id: &SurfaceId) {
    state.notebook.block_docs.attaching.remove(id);
    state.notebook.block_docs.reconnect_wanted.remove(id);
    state.notebook.block_docs.after_sync.remove(id);
    if let Some(sess) = state.notebook.block_docs.sessions.remove(id)
        && sess.attached
    {
        close_remote(state, sess.doc_id, sess.client_id);
    }
    set_block_ot(state, id, false);
}

pub(crate) fn has_pending_ops(state: &State, id: &SurfaceId) -> bool {
    state
        .notebook
        .block_docs
        .sessions
        .get(id)
        .is_some_and(|s| s.in_flight.is_some() || !s.queued.is_empty())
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
        sess.attached = false;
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
    sess.queued.extend(ops);
    flush_session(state, id);
    true
}

fn flush_session(state: &mut State, id: &SurfaceId) {
    let msg = {
        let bd = &mut state.notebook.block_docs;
        let Some(sess) = bd.sessions.get_mut(id) else {
            return;
        };
        if !sess.attached || sess.in_flight.is_some() || sess.queued.is_empty() {
            return;
        }
        bd.next_op += 1;
        let op_id = format!("{}-{}", sess.client_id, bd.next_op);
        let ops = std::mem::take(&mut sess.queued);
        let ops_json = ot::encode_ops_json(&ops);
        let msg = DocBlockOpMessage {
            doc: sess.doc_id.clone(),
            client: sess.client_id.clone(),
            op_id: op_id.clone(),
            base_rev: sess.rev,
            ops_json,
            ..DocBlockOpMessage::new()
        };
        sess.in_flight = Some((op_id, ops));
        msg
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
        .find(|(_, s)| s.attached && s.doc_id == doc && s.client_id == client)
        .map(|(id, _)| id.clone())
}

fn on_ops(state: &mut State, msg: DocBlockOpsMessage, tx: &mut Tx) -> bool {
    let Some(sid) = attached_session(state, &msg.doc, &msg.client) else {
        return false;
    };

    let current_rev = state
        .notebook
        .block_docs
        .sessions
        .get(&sid)
        .map_or(0, |s| s.rev);
    let acks_in_flight = state
        .notebook
        .block_docs
        .sessions
        .get(&sid)
        .and_then(|s| s.in_flight.as_ref())
        .is_some_and(|(id, _)| *id == msg.op_id);
    if msg.rev <= current_rev && !acks_in_flight {
        return true;
    }
    if msg.rev > current_rev + 1 {
        attach(state, &sid, tx);
        return true;
    }

    let stale_ack = acks_in_flight && msg.rev <= current_rev;
    let server_ops = if stale_ack {
        Vec::new()
    } else {
        let Ok(ops) = ot::decode_ops_json(&msg.ops_json) else {
            attach(state, &sid, tx);
            return true;
        };
        ops
    };

    let mut mirror_failed = false;
    let (is_ack, apply_to_view) = {
        let Some(sess) = state.notebook.block_docs.sessions.get_mut(&sid) else {
            return true;
        };
        sess.rev = sess.rev.max(msg.rev);
        match ot::apply_ops(&sess.confirmed, &server_ops) {
            Ok((confirmed, _)) => sess.confirmed = confirmed,
            Err(_) => mirror_failed = true,
        }
        if sess
            .in_flight
            .as_ref()
            .is_some_and(|(id, _)| *id == msg.op_id)
        {
            sess.in_flight = None;
            sess.replayed = false;
            (true, Vec::new())
        } else {
            let mut to_apply = server_ops;
            if let Some((_, inflight_ops)) = &mut sess.in_flight {
                let next_inflight = ot::transform_ops(inflight_ops, &to_apply, false);
                to_apply = ot::transform_ops(&to_apply, inflight_ops, true);
                *inflight_ops = next_inflight;
            }
            if !sess.queued.is_empty() {
                let next_queued = ot::transform_ops(&sess.queued, &to_apply, false);
                to_apply = ot::transform_ops(&to_apply, &sess.queued, true);
                sess.queued = next_queued;
            }
            (false, to_apply)
        }
    };

    let settled = !state
        .notebook
        .block_docs
        .sessions
        .get(&sid)
        .is_some_and(|s| s.in_flight.is_some() || !s.queued.is_empty());

    let mut needs_reattach = mirror_failed;
    if let Some(open) = state.notebook.surface_mut(&sid).and_then(Surface::open_mut)
        && let Draft::AttnDoc(ed) = &mut open.draft
    {
        if !apply_to_view.is_empty() && ed.apply_remote_ops(&apply_to_view).is_err() {
            needs_reattach = true;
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
    if let Some(sess) = state.notebook.block_docs.sessions.get_mut(&sid)
        && std::mem::take(&mut sess.replayed)
    {
        sess.in_flight = None;
    }
    attach(state, &sid, tx);
    true
}
