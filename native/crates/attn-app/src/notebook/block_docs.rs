use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{
    DocBlockCloseMessage, DocBlockOpMessage, DocBlockOpenMessage, DocBlockOpsMessage,
    DocBlockRefusedMessage, DocBlockSnapshotMessage,
};
use rune::Tx;

use super::model::{Draft, Home, Surface, SurfaceId};
use crate::State;
use crate::attndoc::ot::{self, BlockOp};

#[derive(Default)]
pub(crate) struct BlockDocs {
    sessions: BTreeMap<SurfaceId, Session>,
    attaching: BTreeMap<SurfaceId, u64>,
    reconnect_wanted: BTreeSet<SurfaceId>,
    attach_gen: u64,
    next_op: u64,
}

struct Session {
    doc_id: String,
    client_id: String,
    rev: i64,
    in_flight: Option<(String, Vec<BlockOp>)>,
    queued: Vec<BlockOp>,
}

pub(crate) fn attach(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    detach(state, id);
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
        return;
    };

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
        move |state, answer, _| {
            let Ok(reply) = answer.outcome() else {
                clear_attaching_if(state, &sid, attach_gen);
                return;
            };
            let Some(snap) = reply.parse::<DocBlockSnapshotMessage>() else {
                clear_attaching_if(state, &sid, attach_gen);
                return;
            };
            if !snap.success {
                clear_attaching_if(state, &sid, attach_gen);
                return;
            }
            let (Some(doc_id), Some(client_id)) = (snap.doc, snap.client) else {
                clear_attaching_if(state, &sid, attach_gen);
                return;
            };
            if snap.raw_fallback == Some(true)
                || state.notebook.block_docs.attaching.get(&sid) != Some(&attach_gen)
            {
                clear_attaching_if(state, &sid, attach_gen);
                close_remote(state, doc_id, client_id);
                return;
            }
            state.notebook.block_docs.attaching.remove(&sid);
            let parsed_doc = match snap.doc_json.as_deref() {
                Some(raw) => match crate::attndoc::parse_tolerant(raw) {
                    crate::attndoc::ParseOutcome::Parsed { doc, .. } => Some(doc),
                    crate::attndoc::ParseOutcome::RawFallback { .. } => {
                        close_remote(state, doc_id, client_id);
                        return;
                    }
                },
                None => None,
            };
            let Some(surface) = state.notebook.surface_mut(&sid).filter(|s| s.load == load) else {
                close_remote(state, doc_id, client_id);
                return;
            };
            let Some(open) = surface.open_mut() else {
                close_remote(state, doc_id, client_id);
                return;
            };
            let Draft::AttnDoc(ed) = &mut open.draft else {
                close_remote(state, doc_id, client_id);
                return;
            };
            if let Some(doc) = parsed_doc {
                ed.follow_doc(doc);
            }
            open.disk = ed.to_canonical_json();
            open.clean_rev = ed.edit_rev;
            open.block_ot = true;
            open.edited_at = None;
            if let Some(prev) = state.notebook.block_docs.sessions.insert(
                sid,
                Session {
                    doc_id,
                    client_id,
                    rev: snap.rev.unwrap_or(0),
                    in_flight: None,
                    queued: Vec::new(),
                },
            ) {
                close_remote(state, prev.doc_id, prev.client_id);
            }
        },
        tx,
    );
}

fn clear_attaching_if(state: &mut State, sid: &SurfaceId, expected: u64) {
    if state.notebook.block_docs.attaching.get(sid) == Some(&expected) {
        state.notebook.block_docs.attaching.remove(sid);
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
    if let Some(sess) = state.notebook.block_docs.sessions.remove(id) {
        close_remote(state, sess.doc_id, sess.client_id);
    }
    if state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .is_some_and(|o| o.block_ot)
        && let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut)
    {
        open.block_ot = false;
    }
}

pub(crate) fn disconnected(state: &mut State) {
    let bd = &mut state.notebook.block_docs;
    for id in bd.sessions.keys().chain(bd.attaching.keys()) {
        bd.reconnect_wanted.insert(id.clone());
    }
    bd.sessions.clear();
    bd.attaching.clear();
    if let Some(open) = state
        .notebook
        .fullscreen
        .as_mut()
        .and_then(Surface::open_mut)
    {
        open.block_ot = false;
    }
    for surface in state.notebook.tiles.values_mut() {
        if let Some(open) = surface.open_mut() {
            open.block_ot = false;
        }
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
        if sess.in_flight.is_some() || sess.queued.is_empty() {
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

fn on_ops(state: &mut State, msg: DocBlockOpsMessage, tx: &mut Tx) -> bool {
    let sid = state
        .notebook
        .block_docs
        .sessions
        .iter()
        .find(|(_, s)| s.doc_id == msg.doc && s.client_id == msg.client)
        .map(|(id, _)| id.clone());
    let Some(sid) = sid else {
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

    let server_ops = if acks_in_flight {
        Vec::new()
    } else {
        let Ok(ops) = ot::decode_ops_json(&msg.ops_json) else {
            attach(state, &sid, tx);
            return true;
        };
        ops
    };

    let (is_ack, apply_to_view) = {
        let Some(sess) = state.notebook.block_docs.sessions.get_mut(&sid) else {
            return true;
        };
        sess.rev = sess.rev.max(msg.rev);
        if sess
            .in_flight
            .as_ref()
            .is_some_and(|(id, _)| *id == msg.op_id)
        {
            sess.in_flight = None;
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

    let mut needs_reattach = false;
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
    true
}

fn on_refused(state: &mut State, msg: DocBlockRefusedMessage, tx: &mut Tx) -> bool {
    let sid = state
        .notebook
        .block_docs
        .sessions
        .iter()
        .find(|(_, s)| s.doc_id == msg.doc && s.client_id == msg.client)
        .map(|(id, _)| id.clone());
    let Some(sid) = sid else {
        return false;
    };
    attach(state, &sid, tx);
    true
}
