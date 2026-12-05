//! The window's live documents. Each Notebook note an editor shows is its own client of the
//! daemon's live document: its typing goes out as ops, one in flight, everyone's entries come back
//! in rev order, a lost connection or a refusal reopens it, and once no editor shows it and the
//! daemon holds all that was typed, it closes.

use std::collections::BTreeMap;

use attn_protocol::{
    LiveDocCloseMessage, LiveDocOp, LiveDocOpMessage, LiveDocOpenMessage, LiveDocSplice,
};
use rune::Tx;
use serde::Deserialize;

use super::live::{Client, Entry, Snapshot, Splice};
use super::model::{Doc, Draft, Home, Open, Surface, SurfaceId};
use crate::State;
use crate::requests::Answer;

#[derive(Default)]
pub(crate) struct LiveDocs {
    slots: BTreeMap<u64, Slot>,
    next: u64,
}

struct Slot {
    path: String,
    client: Client,
    link: Link,
    /// The daemon refused this slot's op since it last confirmed one.
    refused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Joined,
    /// The daemon no longer counts this client: its connection ended, or the app closed it after
    /// a refusal or an entry it could not follow.
    Lost,
    Reopening,
    /// The daemon refused the same typing twice in a row: nothing more is sent, and the editor
    /// says why.
    Stopped,
}

impl LiveDocs {
    fn slot_of(&self, doc: &str, client: &str) -> Option<u64> {
        self.slots
            .iter()
            .find(|(_, s)| s.client.doc == doc && s.client.id == client)
            .map(|(key, _)| *key)
    }
}

/// Whether `path`, read from `home`, is a live document: a `.md` note of the Notebook, the
/// files the daemon keeps as live documents.
pub(crate) fn is_live(home: &Home, path: &str) -> bool {
    matches!(home, Home::Notebook(_))
        && std::path::Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// Opens the live document at `path` for the surface, which shows it once the snapshot comes,
/// unless the surface started to open something else meanwhile.
pub(crate) fn open(
    state: &mut State,
    id: &SurfaceId,
    path: String,
    home: Home,
    load: u64,
    tx: &mut Tx,
) {
    let (id, asked) = (id.clone(), path.clone());
    state.ask(
        move |request_id| LiveDocOpenMessage {
            path: asked,
            request_id: Some(request_id),
            ..LiveDocOpenMessage::new()
        },
        move |state, answer, tx| {
            let opened = snapshot(answer);
            let current = state.notebook.surface(&id).is_some_and(|s| s.load == load);
            match opened {
                Ok(snapshot) if !current => close(state, &snapshot.doc, &snapshot.client),
                Ok(snapshot) => {
                    let key = state.notebook.live.next;
                    state.notebook.live.next += 1;
                    let text = snapshot.document.fragment.text.clone();
                    state.notebook.live.slots.insert(
                        key,
                        Slot {
                            path: path.clone(),
                            client: Client::opened(snapshot),
                            link: Link::Joined,
                            refused: false,
                        },
                    );
                    let Some(surface) = state.notebook.surface_mut(&id) else {
                        return;
                    };
                    surface.show(Open::live(home, path.clone(), &text, key));
                    if surface.on_notebook() {
                        super::io::backlinks(state, &id, path, tx);
                    }
                }
                Err(_) if !current => {}
                Err(error) => {
                    if let Some(surface) = state.notebook.surface_mut(&id) {
                        surface.doc = Doc::Failed { path, error };
                    }
                }
            }
        },
        tx,
    );
}

fn snapshot(answer: Answer) -> Result<Snapshot, String> {
    let reply = answer.outcome()?;
    serde_json::from_value(reply.body).map_err(|e| format!("Could not read this note: {e}"))
}

fn close(state: &mut State, doc: &str, client: &str) {
    let _ = state.daemon.send(&LiveDocCloseMessage {
        doc: doc.to_owned(),
        client: client.to_owned(),
        ..LiveDocCloseMessage::new()
    });
}

/// Takes what the user changed in the surface's editor since last asked: a live note keeps it
/// to send; any other file saves whole, so its changes need no record.
pub(crate) fn flush(state: &mut State, id: &SurfaceId) {
    let notebook = &mut state.notebook;
    let surface = match id {
        SurfaceId::Fullscreen => notebook.fullscreen.as_mut(),
        SurfaceId::Tile(tile) => notebook.tiles.get_mut(tile),
    };
    let Some(open) = surface.and_then(Surface::open_mut) else {
        return;
    };
    let Draft::Note(editor) = &mut open.draft else {
        return;
    };
    let splices = editor.doc.take_splices();
    if splices.is_empty() {
        return;
    }
    if let Some(slot) = open.live.and_then(|key| notebook.live.slots.get_mut(&key)) {
        slot.client.typed(splices);
    }
}

fn surface_ids(state: &State) -> Vec<SurfaceId> {
    state
        .notebook
        .fullscreen
        .iter()
        .map(|_| SurfaceId::Fullscreen)
        .chain(state.notebook.tiles.keys().cloned().map(SurfaceId::Tile))
        .collect()
}

/// The live document each surface shows, by its slot.
fn shown(state: &State) -> BTreeMap<u64, SurfaceId> {
    surface_ids(state)
        .into_iter()
        .filter_map(|id| {
            let key = state.notebook.surface(&id)?.open()?.live?;
            Some((key, id))
        })
        .collect()
}

/// Sends what each editor typed, reopens what the daemon lost, and closes what no editor shows
/// once the daemon holds it all.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    for id in surface_ids(state) {
        flush(state, &id);
    }
    let shown = shown(state);
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let keys: Vec<u64> = state.notebook.live.slots.keys().copied().collect();
    for key in keys {
        let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
            continue;
        };
        let wanted = shown.contains_key(&key) || !slot.client.settled();
        match slot.link {
            Link::Lost if !wanted => {
                state.notebook.live.slots.remove(&key);
            }
            Link::Lost if connected => reopen(state, key, tx),
            Link::Lost => {}
            Link::Reopening => {}
            Link::Stopped if !shown.contains_key(&key) => {
                state.notebook.live.slots.remove(&key);
            }
            Link::Stopped => {}
            Link::Joined => {
                if let Some(op) = slot.client.next_op() {
                    let message = LiveDocOpMessage {
                        doc: slot.client.doc.clone(),
                        client: slot.client.id.clone(),
                        op: wire_op(op),
                        ..LiveDocOpMessage::new()
                    };
                    if state.daemon.send(&message).is_err()
                        && let Some(slot) = state.notebook.live.slots.get_mut(&key)
                    {
                        slot.link = Link::Lost;
                    }
                } else if !wanted && let Some(slot) = state.notebook.live.slots.remove(&key) {
                    close(state, &slot.client.doc, &slot.client.id);
                }
            }
        }
    }
}

fn wire_op(op: super::live::Op) -> LiveDocOp {
    let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    LiveDocOp {
        id: op.id,
        base: count(op.base),
        client: None,
        splices: Some(
            op.splices
                .into_iter()
                .map(|s| LiveDocSplice {
                    at: count(s.at),
                    del: (s.del > 0).then(|| count(s.del)),
                    ins: (!s.ins.is_empty()).then_some(s.ins),
                })
                .collect(),
        ),
    }
}

/// The connection ended: the daemon dropped every client it carried.
pub(crate) fn disconnected(state: &mut State) {
    for slot in state.notebook.live.slots.values_mut() {
        slot.link = Link::Lost;
    }
}

/// Opens the document again for slot `key` and moves the editor to the daemon's text, keeping
/// what the user typed.
fn reopen(state: &mut State, key: u64, tx: &mut Tx) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    slot.link = Link::Reopening;
    let path = slot.path.clone();
    state.ask(
        move |request_id| LiveDocOpenMessage {
            path,
            request_id: Some(request_id),
            ..LiveDocOpenMessage::new()
        },
        move |state, answer, _| {
            let refused = matches!(&answer, Answer::Reply(_));
            match snapshot(answer) {
                Ok(snapshot) => {
                    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
                        return close(state, &snapshot.doc, &snapshot.client);
                    };
                    let theirs = slot.client.reopened(snapshot);
                    slot.link = Link::Joined;
                    apply_remote(state, key, &theirs);
                }
                Err(error) if refused => {
                    state.notebook.live.slots.remove(&key);
                    if let Some(id) = shown(state).get(&key).cloned()
                        && let Some(surface) = state.notebook.surface_mut(&id)
                    {
                        let path = surface.path().unwrap_or_default().to_owned();
                        surface.doc = Doc::Failed { path, error };
                    }
                }
                Err(_) => {
                    if let Some(slot) = state.notebook.live.slots.get_mut(&key) {
                        slot.link = Link::Lost;
                    }
                }
            }
        },
        tx,
    );
}

/// Applies another writer's splices to the editor that shows slot `key`, if one does.
fn apply_remote(state: &mut State, key: u64, splices: &[Splice]) {
    if splices.is_empty() {
        return;
    }
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    if let Some(Open {
        draft: Draft::Note(editor),
        ..
    }) = state.notebook.surface_mut(&id).and_then(Surface::open_mut)
    {
        editor.doc.apply_remote(splices);
        editor.refresh();
    }
}

#[derive(Deserialize)]
struct Addressed {
    doc: String,
    client: String,
    #[serde(default)]
    entries: Vec<Entry>,
    #[serde(default)]
    path: String,
    #[serde(default)]
    error: String,
}

/// Takes a live document's own message for a client of this window: entries to apply, a refusal
/// that reopens it, or the new path of a renamed file. False for anything else.
pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    if reply.request_id != attn_client::LIVE_DOC_ID {
        return false;
    }
    let Ok(message) = serde_json::from_value::<Addressed>(reply.body.clone()) else {
        return false;
    };
    let Some(key) = state.notebook.live.slot_of(&message.doc, &message.client) else {
        return false;
    };
    match reply.event.as_str() {
        "live_doc_ops" => {
            for entry in &message.entries {
                let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
                    break;
                };
                if entry
                    .op
                    .as_ref()
                    .is_some_and(|op| op.client == slot.client.id)
                {
                    slot.refused = false;
                }
                match slot.client.receive(entry) {
                    Ok(theirs) => apply_remote(state, key, &theirs),
                    Err(_) => {
                        lose(state, key);
                        break;
                    }
                }
            }
        }
        "live_doc_refused" => refused(state, key, &message.error),
        "live_doc_snapshot" if !message.path.is_empty() => renamed(state, key, message.path, tx),
        _ => {}
    }
    true
}

/// Closes slot `key`'s client, which the daemon still counts, so that it opens again.
fn lose(state: &mut State, key: u64) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    slot.link = Link::Lost;
    let (doc, client) = (slot.client.doc.clone(), slot.client.id.clone());
    close(state, &doc, &client);
}

/// The daemon refused slot `key`'s op. Once, it opens again and sends what the daemon lacks;
/// twice in a row, the typing cannot be kept, so it stops and the editor says why.
fn refused(state: &mut State, key: u64, error: &str) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    if !slot.refused {
        slot.refused = true;
        return lose(state, key);
    }
    slot.link = Link::Stopped;
    let (doc, client, path) = (
        slot.client.doc.clone(),
        slot.client.id.clone(),
        slot.path.clone(),
    );
    close(state, &doc, &client);
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    if let Some(open) = state.notebook.surface_mut(&id).and_then(Surface::open_mut) {
        open.save.error = Some(format!("Could not keep your edit of {path}: {error}"));
    }
}

/// The note's file moved to `path`: the document, its rev and the editor stay.
fn renamed(state: &mut State, key: u64, path: String, tx: &mut Tx) {
    if let Some(slot) = state.notebook.live.slots.get_mut(&key) {
        slot.path.clone_from(&path);
    }
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    if let Some(open) = state.notebook.surface_mut(&id).and_then(Surface::open_mut) {
        open.path.clone_from(&path);
    }
    super::io::remember_path(state, &id, &path, tx);
}
