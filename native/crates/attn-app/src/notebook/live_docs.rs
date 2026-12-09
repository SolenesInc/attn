//! The window's live documents. Each Notebook note an editor shows is its own client of the
//! daemon's live document: its typing goes out as ops, one in flight, everyone's entries come back
//! in rev order, a lost connection or a refusal reopens it, and once no editor shows it and the
//! daemon holds all that was typed, it closes.

use std::collections::BTreeMap;
use std::ops::Range;

use attn_protocol::{
    DocThreadActMessage, LiveDocCloseMessage, LiveDocOp, LiveDocOpMessage, LiveDocOpenMessage,
    LiveDocRefineMessage, LiveDocRevertMessage, LiveDocReviewMessage, LiveDocSplice,
    LiveDocSuggestionMessage,
};
use rune::Tx;
use serde::Deserialize;

use super::editor::margin::{Act, Refinement};
use super::live::{
    Author, AuthorKind, Client, Collab, Document, Entry, EntryKind, Fragment, Snapshot, Splice,
    Suggestion, SuggestionState, range_through,
};
use super::model::{Backlinks, Doc, Draft, Home, Open, Surface, SurfaceId};
use crate::requests::Answer;
use crate::{Action, State};

#[derive(Default)]
pub(crate) struct LiveDocs {
    slots: BTreeMap<u64, Slot>,
    attaching: BTreeMap<SurfaceId, (u64, u64)>,
    attach_gen: u64,
    next: u64,
}

struct Slot {
    home: Home,
    path: String,
    target_path: String,
    target_host: Option<String>,
    /// The Notebook folder when the note was opened from the Notebook; `None` for other locations.
    notebook: Option<String>,
    client: Client,
    link: Link,
    /// The daemon refused this slot's op since it last confirmed one.
    refused: bool,
    /// Refinements the user asked for whose suggestion the daemon has not sent yet.
    asking: Vec<Asking>,
    /// Draft comment threads waiting for pending local typing ops to settle before sending.
    opening: Vec<PendingThread>,
    /// Surface awaiting a disk hash refresh once detached unsettled ops finish draining.
    refresh_surface: Option<(SurfaceId, u64)>,
    asked: u64,
}

struct PendingThread {
    id: SurfaceId,
    range: Range<usize>,
    quote: String,
    text: String,
    restore: super::collab::OpenRestore,
}

/// A refinement the user asked for, shown as a pending suggestion where it stands in the
/// editor's text until the daemon's own arrives. It goes out once the daemon holds all the user
/// typed, so its range is in the daemon's text.
struct Asking {
    shown: Suggestion,
    sent: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Link {
    Joined,
    /// The daemon no longer counts this client: its connection ended, or the app closed it after
    /// a refusal or an entry it could not follow.
    Lost,
    Reopening,
    /// The daemon cannot take this slot's typing, for `why`: it refused it twice in a row,
    /// refused to open the note again, or the window's Notebook is now another folder. Nothing
    /// more is sent. The slot stays, holding the text, until the user has `seen` it in an editor
    /// that says why and leaves that editor.
    Stopped {
        why: String,
        seen: bool,
    },
}

impl LiveDocs {
    fn slot_of(&self, doc: &str, client: &str) -> Option<u64> {
        self.slots
            .iter()
            .find(|(_, s)| s.client.doc == doc && s.client.id == client)
            .map(|(key, _)| *key)
    }

    /// Whether the daemon holds all that slot `key` typed; true for a slot that is gone.
    pub(crate) fn settled(&self, key: u64) -> bool {
        self.slots.get(&key).is_none_or(|s| s.client.settled())
    }

    /// The stopped slot of target `(target_path, target_host)` whose text the user has not seen yet.
    fn unseen(&self, target_path: &str, target_host: &Option<String>) -> Option<u64> {
        self.slots
            .iter()
            .find(|(_, s)| {
                s.target_path == target_path
                    && s.target_host == *target_host
                    && matches!(s.link, Link::Stopped { seen: false, .. })
            })
            .map(|(key, _)| *key)
    }
}

fn format_slot_label(slot: &Slot) -> String {
    if slot.notebook.is_some() {
        return slot.path.clone();
    }
    match slot.target_host.as_deref().filter(|h| !h.is_empty()) {
        Some(host) => format!("{} ({host})", slot.target_path),
        None => slot.target_path.clone(),
    }
}

/// Cancels any in-flight `live_doc_open` attachment for surface `id`.
pub(crate) fn cancel_attach(state: &mut State, id: &SurfaceId) {
    state.notebook.live.attaching.remove(id);
}

/// Returns whether surface `id`'s live document (if any) has no unconfirmed local ops.
pub(crate) fn is_settled_on(state: &State, id: &SurfaceId) -> bool {
    state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .and_then(|o| o.live)
        .is_none_or(|key| state.notebook.live.settled(key))
}

/// Queues a draft comment thread on surface `id`'s live document so its offsets shift across any
/// local or remote splices and wait until the slot is joined and settled before sending.
pub(crate) fn queue_thread(
    state: &mut State,
    id: &SurfaceId,
    range: Range<usize>,
    quote: String,
    text: String,
    restore: super::collab::OpenRestore,
    tx: &mut Tx,
) {
    flush(state, id);
    let key = state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .and_then(|o| o.live);
    let Some(key) = key else {
        super::collab::restore_open(
            state,
            id,
            restore,
            "Collab session is not connected.".to_owned(),
            tx,
        );
        return;
    };
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        super::collab::restore_open(
            state,
            id,
            restore,
            "Collab session is not connected.".to_owned(),
            tx,
        );
        return;
    };
    if matches!(slot.link, Link::Stopped { .. }) {
        super::collab::restore_open(
            state,
            id,
            restore,
            "Collab session is not connected.".to_owned(),
            tx,
        );
        return;
    }
    slot.opening.push(PendingThread {
        id: id.clone(),
        range,
        quote,
        text,
        restore,
    });
    send_opening(state, key, tx);
}

fn send_opening(state: &mut State, key: u64, tx: &mut Tx) {
    let pending: Vec<(String, String, i64, PendingThread)> = {
        let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
            return;
        };
        if slot.link != Link::Joined || !slot.client.settled() || slot.opening.is_empty() {
            return;
        }
        let doc = slot.client.doc.clone();
        let client = slot.client.id.clone();
        let base = i64::try_from(slot.client.rev).unwrap_or(i64::MAX);
        std::mem::take(&mut slot.opening)
            .into_iter()
            .map(|item| (doc.clone(), client.clone(), base, item))
            .collect()
    };
    for (doc, client, base, item) in pending {
        let (start, end) = if item.quote.is_empty() {
            (0, 0)
        } else {
            (
                i64::try_from(item.range.start).unwrap_or(0),
                i64::try_from(item.range.end).unwrap_or(0),
            )
        };
        let quote = item.quote;
        let text = item.text;
        let surface_id = item.id;
        let restore = item.restore;
        state.ask(
            move |request_id| DocThreadActMessage {
                request_id,
                doc,
                client,
                act: "open".to_owned(),
                base: Some(base),
                start: Some(start),
                end: Some(end),
                quote: Some(quote),
                kind: Some("comment".to_owned()),
                text: Some(text),
                pending: Some(true),
                ..DocThreadActMessage::new()
            },
            move |state, answer, tx| {
                if let Err((err, sequenced)) =
                    super::collab::finish_thread_answer(state, answer, tx)
                    && !sequenced
                {
                    super::collab::restore_open(state, &surface_id, restore, err, tx);
                }
            },
            tx,
        );
    }
}

fn drain_failed_opening(state: &mut State, key: u64, reason: &str, tx: &mut Tx) {
    let pending = state
        .notebook
        .live
        .slots
        .get_mut(&key)
        .map(|slot| std::mem::take(&mut slot.opening))
        .unwrap_or_default();
    for item in pending {
        super::collab::restore_open(state, &item.id, item.restore, reason.to_owned(), tx);
    }
}

fn notebook_of(home: &Home) -> Option<String> {
    match home {
        Home::Notebook(read_in) => read_in.clone(),
        Home::Folder(_) | Home::Tile { .. } => None,
    }
}

fn unkept(path: &str, why: &str) -> String {
    format!("Could not keep your edit of {path}: {why}")
}

/// Returns `(doc_id, client_id)` when surface `id` is currently attached to a joined live doc.
pub(crate) fn active_ids(state: &State, id: &SurfaceId) -> Option<(String, String)> {
    let key = state.notebook.surface(id)?.open()?.live?;
    let slot = state.notebook.live.slots.get(&key)?;
    (slot.link == Link::Joined).then(|| (slot.client.doc.clone(), slot.client.id.clone()))
}

/// Attaches an already-open markdown surface (Notebook, local folder, or outpost) to the daemon's
/// live document for an active Collab session.
pub(crate) fn attach(
    state: &mut State,
    id: &SurfaceId,
    target_path: String,
    target_host: Option<String>,
    known_collab: Collab,
    load: u64,
    tx: &mut Tx,
) {
    if !known_collab.active {
        return;
    }
    let Some(surface) = state.notebook.surface(id).filter(|s| s.load == load) else {
        return;
    };
    let Some(open) = surface.open() else {
        return;
    };
    if open.live.is_some()
        || open.save.conflict.is_some()
        || state
            .notebook
            .live
            .attaching
            .get(id)
            .is_some_and(|(pending_load, _)| *pending_load == load)
    {
        return;
    }
    if open.save.writing.is_some() {
        schedule_attach_after_save(state, id, target_path, target_host, known_collab, load);
        return;
    }
    let display_path = open.path.clone();
    let home = open.home.clone();
    if let Some(key) = state.notebook.live.unseen(&target_path, &target_host) {
        tell(state, key, tx);
    }
    state.notebook.live.attach_gen += 1;
    let token = state.notebook.live.attach_gen;
    state
        .notebook
        .live
        .attaching
        .insert(id.clone(), (load, token));
    let (id, ask_path, ask_host) = (id.clone(), target_path.clone(), target_host.clone());
    state.ask(
        move |request_id| LiveDocOpenMessage {
            path: ask_path,
            host: ask_host,
            request_id: Some(request_id),
            ..LiveDocOpenMessage::new()
        },
        move |state, answer, tx| {
            let still_wanted =
                state.notebook.live.attaching.get(&id).copied() == Some((load, token));
            if still_wanted {
                state.notebook.live.attaching.remove(&id);
            }
            let opened = snapshot(answer);
            let open_state = state
                .notebook
                .surface(&id)
                .filter(|s| s.load == load)
                .and_then(Surface::open)
                .map(|o| {
                    (
                        o.live.is_none(),
                        o.save.conflict.is_none(),
                        o.save.writing.is_some(),
                        o.dirty(),
                        o.disk.clone(),
                        o.draft.text(),
                    )
                });
            let ready = still_wanted
                && matches!(open_state, Some((true, true, false, _, _, _)))
                && !state.notebook.after_save.contains_key(&id);
            match opened {
                Ok(snapshot)
                    if ready && snapshot.document.collab.as_ref().is_some_and(|c| c.active) =>
                {
                    let (_, _, _, dirty, disk, local) = open_state.expect("checked above");
                    let key = state.notebook.live.next;
                    state.notebook.live.next += 1;
                    let text = snapshot.document.fragment.text.clone();
                    let (client, theirs) = if dirty {
                        Client::attached(&disk, &local, snapshot)
                    } else {
                        (Client::opened(snapshot), Vec::new())
                    };
                    let notebook = notebook_of(&home);
                    state.notebook.live.slots.insert(
                        key,
                        Slot {
                            home,
                            path: display_path.clone(),
                            target_path,
                            target_host,
                            notebook,
                            client,
                            link: Link::Joined,
                            refused: false,
                            asking: Vec::new(),
                            opening: Vec::new(),
                            refresh_surface: None,
                            asked: 0,
                        },
                    );
                    if let Some(open) = state.notebook.surface_mut(&id).and_then(Surface::open_mut)
                    {
                        if dirty {
                            if let Draft::Note(editor) = &mut open.draft {
                                editor.doc.take_splices();
                                if !theirs.is_empty() {
                                    editor.doc.apply_remote(&theirs);
                                    editor.margin.carry(&theirs);
                                    editor.refresh();
                                }
                                editor.margin.live = true;
                            }
                        } else {
                            if open.draft.text() != text {
                                open.draft.follow(&text);
                            }
                            if let Draft::Note(editor) = &mut open.draft {
                                editor.doc.take_splices();
                                editor.margin.live = true;
                            }
                        }
                        open.live = Some(key);
                        open.edited_at = None;
                        open.save = super::model::Save::default();
                    }
                    attribute(state, key);
                    sync_margin(state, key);
                }
                Ok(snapshot) => {
                    let active = snapshot.document.collab.as_ref().is_some_and(|c| c.active);
                    close(state, &snapshot.doc, &snapshot.client);
                    if still_wanted
                        && active
                        && matches!(open_state, Some((true, true, true, _, _, _)))
                    {
                        schedule_attach_after_save(
                            state,
                            &id,
                            target_path,
                            target_host,
                            known_collab,
                            load,
                        );
                    }
                }
                Err(error) if still_wanted => state.window.notify(error, tx),
                Err(_) => {}
            }
        },
        tx,
    );
}

fn schedule_attach_after_save(
    state: &mut State,
    id: &SurfaceId,
    target_path: String,
    target_host: Option<String>,
    known_collab: Collab,
    load: u64,
) {
    if state.notebook.after_save.contains_key(id) {
        return;
    }
    let defer_id = id.clone();
    state.notebook.after_save.insert(
        id.clone(),
        Box::new(move |state, tx| {
            attach(
                state,
                &defer_id,
                target_path,
                target_host,
                known_collab,
                load,
                tx,
            );
        }),
    );
}

/// Detaches surface `id` back to Solo disk-backed editing once Collab ends. Any in-flight op drains
/// through `follow` before closing the daemon client slot and refreshing the disk hash.
pub(crate) fn detach(state: &mut State, id: &SurfaceId, flushed_hash: Option<String>, tx: &mut Tx) {
    cancel_attach(state, id);
    super::collab::on_detached(state, id);
    flush(state, id);
    let (key, load) = {
        let Some(surface) = state.notebook.surface_mut(id) else {
            return;
        };
        let load = surface.load;
        let Some(open) = surface.open_mut() else {
            return;
        };
        let Some(key) = open.live.take() else {
            return;
        };
        let text = open.draft.text();
        open.disk = text;
        open.edited_at = None;
        open.save = super::model::Save::default();
        if let Draft::Note(editor) = &mut open.draft {
            editor.doc.take_splices();
            editor.margin.clear_live();
            editor.attribution = Default::default();
        }
        (key, load)
    };
    drain_failed_opening(state, key, "Collab ended before the comment was sent.", tx);
    if state.notebook.live.settled(key) {
        if let Some(slot) = state.notebook.live.slots.remove(&key) {
            close(state, &slot.client.doc, &slot.client.id);
        }
        if let Some(hash) = flushed_hash.filter(|h| !h.is_empty()) {
            if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut) {
                open.hash = hash;
            }
        } else {
            super::io::refresh_after_detach(state, id, tx);
        }
    } else if let Some(slot) = state.notebook.live.slots.get_mut(&key) {
        slot.refresh_surface = Some((id.clone(), load));
    }
    state.notebook.revision += 1;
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
    let Some(key) = open.live.filter(|_| !splices.is_empty()) else {
        return;
    };
    let inside = editor.attribution.edited_inside(&splices);
    if let Some(slot) = notebook.live.slots.get_mut(&key) {
        slot.carry_asking(&splices);
        slot.carry_opening(&splices);
        editor.margin.carry(&splices);
        slot.client.typed(splices);
        editor.margin.follow_live(
            slot.suggestions(),
            slot.client.threads(),
            slot.client.confirmed.collab.clone(),
            editor.doc.lines(),
        );
    }
    attribute(state, key);
    if !inside.is_empty() {
        send_review(state, key, inside);
    }
}

/// Carries the authorship of slot §key§'s document onto the editor that shows it.
fn attribute(state: &mut State, key: u64) {
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    let notebook = &mut state.notebook;
    let Some(slot) = notebook.live.slots.get(&key) else {
        return;
    };
    let surface = match &id {
        SurfaceId::Fullscreen => notebook.fullscreen.as_mut(),
        SurfaceId::Tile(tile) => notebook.tiles.get_mut(tile),
    };
    if let Some(Open {
        draft: Draft::Note(editor),
        ..
    }) = surface.and_then(Surface::open_mut)
    {
        let client = &slot.client;
        editor
            .attribution
            .follow(&client.confirmed, client.pending(), editor.doc.lines());
    }
}

/// The slot of the note the editor keyed §editor§ shows, when it is live.
fn slot_of_editor(state: &State, editor: &str) -> Option<u64> {
    let id = super::surface_of_editor(editor)?;
    state.notebook.surface(&id)?.open()?.live
}

/// Asks the daemon to mark §edits§ of the note the editor keyed §editor§ shows reviewed.
pub(crate) fn review(state: &mut State, editor: &str, edits: Vec<String>) {
    if let Some(key) = slot_of_editor(state, editor) {
        send_review(state, key, edits);
    }
}

fn send_review(state: &mut State, key: u64, edits: Vec<String>) {
    let Some(slot) = state.notebook.live.slots.get(&key) else {
        return;
    };
    let _ = state.daemon.send(&LiveDocReviewMessage {
        doc: slot.client.doc.clone(),
        client: slot.client.id.clone(),
        edits,
        ..LiveDocReviewMessage::new()
    });
}

/// Asks the daemon to take back edit §edit§ of the note the editor keyed §editor§ shows.
pub(crate) fn revert(state: &mut State, editor: &str, edit: &str) {
    let Some(slot) =
        slot_of_editor(state, editor).and_then(|key| state.notebook.live.slots.get(&key))
    else {
        return;
    };
    let _ = state.daemon.send(&LiveDocRevertMessage {
        doc: slot.client.doc.clone(),
        client: slot.client.id.clone(),
        edit: edit.to_owned(),
        ..LiveDocRevertMessage::new()
    });
}

impl Slot {
    /// Moves the refinements not answered yet over `splices`, changes to the editor's text. One
    /// not sent yet asks for its passage as it is when it goes, so it stays pending.
    fn carry_asking(&mut self, splices: &[Splice]) {
        for asking in &mut self.asking {
            let was = asking.shown.state;
            asking.shown = splices
                .iter()
                .fold(asking.shown.clone(), Suggestion::through);
            if !asking.sent {
                asking.shown.state = was;
            }
        }
    }

    fn carry_opening(&mut self, splices: &[Splice]) {
        for item in &mut self.opening {
            if !item.quote.is_empty() {
                item.range = splices.iter().fold(item.range.clone(), range_through);
            }
        }
    }

    /// The suggestions the editor shows, where they stand in its text: the daemon's, then the
    /// refinements it has not answered yet.
    fn suggestions(&self) -> Vec<Suggestion> {
        let mut all = self.client.suggestions();
        all.extend(self.asking.iter().map(|a| a.shown.clone()));
        all
    }
}

/// Carries slot `key`'s suggestions, threads, and collab metadata onto the editor that shows it.
fn sync_margin(state: &mut State, key: u64) {
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    let notebook = &mut state.notebook;
    let Some(slot) = notebook.live.slots.get(&key) else {
        return;
    };
    let surface = match &id {
        SurfaceId::Fullscreen => notebook.fullscreen.as_mut(),
        SurfaceId::Tile(tile) => notebook.tiles.get_mut(tile),
    };
    if let Some(Open {
        draft: Draft::Note(editor),
        ..
    }) = surface.and_then(Surface::open_mut)
    {
        editor.margin.follow_live(
            slot.suggestions(),
            slot.client.threads(),
            slot.client.confirmed.collab.clone(),
            editor.doc.lines(),
        );
        notebook.revision += 1;
    }
}

/// Asks for `how` of `range`, bytes of the editor's text, in the note the editor keyed `editor`
/// shows, with `ask` the user's words for a typed ask. A pending suggestion shows at once; the
/// daemon starts the refinement once it holds all the user typed. Answers the suggestion's id.
pub(crate) fn refine(
    state: &mut State,
    editor: &str,
    range: std::ops::Range<usize>,
    how: Refinement,
    ask: String,
) -> Option<String> {
    let surface = super::surface_of_editor(editor)?;
    flush(state, &surface);
    let key = slot_of_editor(state, editor)?;
    let slot = state.notebook.live.slots.get_mut(&key)?;
    if matches!(slot.link, Link::Stopped { .. }) || range.is_empty() {
        return None;
    }
    let asked = slot.client.text().get(range.clone())?.to_owned();
    slot.asked += 1;
    let id = format!("{}-s{}", slot.client.id, slot.asked);
    slot.asking.push(Asking {
        shown: Suggestion {
            id: id.clone(),
            edit: String::new(),
            author: Author {
                kind: AuthorKind::Refine,
                session_id: String::new(),
                harness: String::new(),
                name: String::new(),
                model_call: String::new(),
            },
            action: how.wire().to_owned(),
            ask,
            note: String::new(),
            start: range.start,
            end: range.end,
            asked,
            state: SuggestionState::Pending,
            alternatives: Vec::new(),
            error: String::new(),
            mode: how.mode(),
        },
        sent: false,
    });
    send_asking(state, key);
    sync_margin(state, key);
    Some(id)
}

/// Sends slot `key`'s refinements not sent yet, once the daemon holds all the user typed: their
/// ranges are then in the daemon's text at the slot's rev.
fn send_asking(state: &mut State, key: u64) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    if slot.link != Link::Joined || !slot.client.settled() {
        return;
    }
    let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let (doc, client, base) = (
        slot.client.doc.clone(),
        slot.client.id.clone(),
        count(slot.client.rev),
    );
    let messages: Vec<LiveDocRefineMessage> = slot
        .asking
        .iter_mut()
        .filter(|a| !a.sent)
        .map(|a| {
            a.sent = true;
            let s = &a.shown;
            LiveDocRefineMessage {
                doc: doc.clone(),
                client: client.clone(),
                suggestion: s.id.clone(),
                base,
                start: count(s.start),
                end: count(s.end),
                action: s.action.clone(),
                ask: (!s.ask.is_empty()).then(|| s.ask.clone()),
                ..LiveDocRefineMessage::new()
            }
        })
        .collect();
    for message in messages {
        let _ = state.daemon.send(&message);
    }
}

/// Accepts, drops or retries suggestion `id` of the note the editor keyed `editor` shows. A
/// refinement the daemon has not answered yet can only be dropped.
pub(crate) fn act(state: &mut State, editor: &str, id: &str, act: Act) {
    let Some(key) = slot_of_editor(state, editor) else {
        return;
    };
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    if let Some(at) = slot.asking.iter().position(|a| a.shown.id == id) {
        if act != Act::Dismiss {
            return;
        }
        let asking = slot.asking.remove(at);
        if !asking.sent {
            return sync_margin(state, key);
        }
    }
    let (alternative, ask) = match &act {
        Act::Accept(i) => (Some(i64::try_from(*i).unwrap_or(i64::MAX)), None),
        Act::Retry(ask) => (None, ask.clone()),
        Act::Dismiss => (None, None),
    };
    let message = LiveDocSuggestionMessage {
        doc: slot.client.doc.clone(),
        client: slot.client.id.clone(),
        suggestion: id.to_owned(),
        act: act.wire().to_owned(),
        alternative,
        ask,
        ..LiveDocSuggestionMessage::new()
    };
    let _ = state.daemon.send(&message);
    sync_margin(state, key);
}

/// The daemon refused to refine, or to accept, drop or retry, suggestion `id` of slot `key`:
/// the window says why, and a refinement it never took goes.
fn suggestion_refused(state: &mut State, key: u64, id: &str, error: &str, tx: &mut Tx) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    let asked = slot.asking.iter().any(|a| a.shown.id == id);
    slot.asking.retain(|a| a.shown.id != id);
    sync_margin(state, key);
    let said = if asked {
        format!("Could not refine this passage: {error}")
    } else {
        format!("Could not change this suggestion: {error}")
    };
    state.window.notify(said, tx);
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

/// The live document each surface's editor shows and edits now, by its slot: not the editor a
/// surface still shows while it loads another file.
fn editing(state: &State) -> BTreeMap<u64, SurfaceId> {
    surface_ids(state)
        .into_iter()
        .filter_map(|id| {
            let Doc::Open(open) = &state.notebook.surface(&id)?.doc else {
                return None;
            };
            Some((open.live?, id))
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
    let editing = editing(state);
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let notebook = super::notebook_root(state);
    let keys: Vec<u64> = state.notebook.live.slots.keys().copied().collect();
    for key in keys {
        let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
            continue;
        };
        let on_screen = shown.contains_key(&key);
        let wanted = on_screen || !slot.client.settled();
        let moved = slot.notebook.is_some() && slot.notebook != notebook;
        if let Link::Stopped { seen, .. } = &mut slot.link {
            if editing.contains_key(&key) {
                *seen = true;
            } else if *seen && !on_screen {
                state.notebook.live.slots.remove(&key);
            }
            continue;
        }
        match slot.link {
            Link::Lost if !wanted => {
                state.notebook.live.slots.remove(&key);
            }
            Link::Lost if connected && moved && !slot.client.settled() => {
                stop(state, key, "the Notebook is now another folder", tx);
            }
            Link::Lost if connected && moved => {}
            Link::Lost if connected => reopen(state, key, tx),
            Link::Lost => {}
            Link::Reopening | Link::Stopped { .. } => {}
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
                    if let Some((surf_id, expected_load)) = slot.refresh_surface
                        && state.notebook.surface(&surf_id).is_some_and(|s| {
                            s.load == expected_load && s.open().is_some_and(|o| o.live.is_none())
                        })
                    {
                        super::io::refresh_after_detach(state, &surf_id, tx);
                    }
                } else {
                    send_asking(state, key);
                    send_opening(state, key, tx);
                }
            }
        }
    }
    let ready: Vec<SurfaceId> = state
        .notebook
        .after_save
        .keys()
        .filter(|id| {
            state
                .notebook
                .surface(id)
                .and_then(Surface::open)
                .and_then(|o| o.live)
                .is_some_and(|key| state.notebook.live.settled(key))
        })
        .cloned()
        .collect();
    for id in ready {
        if let Some(then) = state.notebook.after_save.remove(&id) {
            then(state, tx);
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
        if !matches!(slot.link, Link::Stopped { .. }) {
            slot.link = Link::Lost;
        }
    }
}

/// Opens the document again for slot `key` and moves the editor to the daemon's text, keeping
/// what the user typed.
fn reopen(state: &mut State, key: u64, tx: &mut Tx) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    slot.link = Link::Reopening;
    let path = slot.target_path.clone();
    let host = slot.target_host.clone();
    state.ask(
        move |request_id| LiveDocOpenMessage {
            path,
            host,
            request_id: Some(request_id),
            ..LiveDocOpenMessage::new()
        },
        move |state, answer, tx| {
            let refused = matches!(&answer, Answer::Reply(_));
            match snapshot(answer) {
                Ok(snapshot) => {
                    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
                        return close(state, &snapshot.doc, &snapshot.client);
                    };
                    let theirs = slot.client.reopened(snapshot);
                    let collab_active = slot
                        .client
                        .confirmed
                        .collab
                        .as_ref()
                        .is_some_and(|c| c.active);
                    slot.link = Link::Joined;
                    slot.carry_asking(&theirs);
                    slot.carry_opening(&theirs);
                    let held = &slot.client.confirmed.suggestions;
                    slot.asking
                        .retain(|a| !held.iter().any(|s| s.id == a.shown.id));
                    for asking in &mut slot.asking {
                        asking.sent = false;
                    }
                    apply_remote(state, key, &theirs, tx);
                    attribute(state, key);
                    sync_margin(state, key);
                    if !collab_active && let Some(id) = shown(state).get(&key).cloned() {
                        detach(state, &id, None, tx);
                    }
                }
                Err(error) if refused && !state.notebook.live.settled(key) => {
                    stop(state, key, &error, tx);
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
fn apply_remote(state: &mut State, key: u64, splices: &[Splice], tx: &mut Tx) {
    if splices.is_empty() {
        return;
    }
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    let editor_key = super::view::key(&id, "editor");
    let mut had_cell = None;
    if let Some(Open {
        draft: Draft::Note(editor),
        ..
    }) = state.notebook.surface_mut(&id).and_then(Surface::open_mut)
    {
        had_cell = editor.active_table_cell_key(&editor_key);
        editor.doc.apply_remote(splices);
        editor.margin.carry(splices);
        editor.refresh();
    }
    super::restore_table_focus(state, &id, had_cell, tx);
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
    #[serde(default)]
    op_id: String,
    #[serde(default)]
    suggestion: String,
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
                    Ok(theirs) => {
                        slot.carry_asking(&theirs);
                        slot.carry_opening(&theirs);
                        if entry.kind == EntryKind::Suggest
                            && let Some(s) = &entry.suggestion
                        {
                            slot.asking.retain(|a| a.shown.id != s.id);
                        }
                        apply_remote(state, key, &theirs, tx);
                    }
                    Err(_) => {
                        lose(state, key);
                        break;
                    }
                }
            }
            attribute(state, key);
            sync_margin(state, key);
            let ended = state
                .notebook
                .live
                .slots
                .get(&key)
                .is_some_and(|s| s.client.confirmed.collab.as_ref().is_none_or(|c| !c.active));
            if ended && let Some(id) = shown(state).get(&key).cloned() {
                detach(state, &id, None, tx);
            }
        }
        "live_doc_refused" if !message.suggestion.is_empty() => {
            suggestion_refused(state, key, &message.suggestion, &message.error, tx);
        }
        "live_doc_refused" if message.op_id.is_empty() => {
            state.window.notify(
                format!("Could not change this note's review: {}", message.error),
                tx,
            );
        }
        "live_doc_refused" => refused(state, key, &message.error, tx),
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
fn refused(state: &mut State, key: u64, error: &str, tx: &mut Tx) {
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    if !slot.refused {
        slot.refused = true;
        return lose(state, key);
    }
    let (doc, client) = (slot.client.doc.clone(), slot.client.id.clone());
    close(state, &doc, &client);
    stop(state, key, error, tx);
}

/// Slot `key`'s typing cannot reach its note: nothing more is sent. The editor that shows it
/// keeps the text and says why; with no editor showing it, the slot is held where the user can
/// reach it.
fn stop(state: &mut State, key: u64, why: &str, tx: &mut Tx) {
    let editor = editing(state).get(&key).cloned();
    let Some(slot) = state.notebook.live.slots.get_mut(&key) else {
        return;
    };
    slot.link = Link::Stopped {
        why: why.to_owned(),
        seen: editor.is_some(),
    };
    if let Some(id) = editor.as_ref() {
        state.notebook.after_save.remove(id);
    }
    let label = format_slot_label(slot);
    let said = unkept(&label, why);
    drain_failed_opening(state, key, why, tx);
    match editor {
        Some(id) => {
            if let Some(open) = state.notebook.surface_mut(&id).and_then(Surface::open_mut) {
                open.save.error = Some(said);
            }
        }
        None => hold(state, key, tx),
    }
}

/// Keeps stopped slot `key`, which no editor shows, where the user can reach it: the window
/// says so and offers to show it. A tile window draws no notices, so it hands the text to the
/// main window, which holds it instead.
fn hold(state: &mut State, key: u64, tx: &mut Tx) {
    if state.window.tile.is_none() {
        return tell(state, key, tx);
    }
    let Some(slot) = state.notebook.live.slots.remove(&key) else {
        return;
    };
    let Link::Stopped { why, .. } = slot.link else {
        return;
    };
    let text = slot.client.text();
    let (home, path, target_path, target_host, notebook, doc, client) = (
        slot.home,
        slot.path,
        slot.target_path,
        slot.target_host,
        slot.notebook,
        slot.client.doc,
        slot.client.id,
    );
    crate::desktop::to_main(
        state,
        Box::new(move |state: &mut State, tx: &mut Tx| {
            let key = state.notebook.live.next;
            state.notebook.live.next += 1;
            let snapshot = Snapshot {
                doc,
                client,
                rev: 0,
                document: Document {
                    fragment: Fragment {
                        text,
                        ..Fragment::default()
                    },
                    ..Document::default()
                },
            };
            state.notebook.live.slots.insert(
                key,
                Slot {
                    home,
                    path,
                    target_path,
                    target_host,
                    notebook,
                    client: Client::opened(snapshot),
                    link: Link::Stopped { why, seen: false },
                    refused: false,
                    asking: Vec::new(),
                    opening: Vec::new(),
                    refresh_surface: None,
                    asked: 0,
                },
            );
            tell(state, key, tx);
        }),
    );
}

/// Tells the window that stopped slot `key`'s note could not take its typing, offering to show
/// it.
fn tell(state: &mut State, key: u64, tx: &mut Tx) {
    let Some(slot) = state.notebook.live.slots.get(&key) else {
        return;
    };
    let Link::Stopped { why, .. } = &slot.link else {
        return;
    };
    let label = format_slot_label(slot);
    let said = unkept(&label, why);
    state.window.notify_offering_for(
        said,
        "Show",
        Action::ShowUnkeptTyping { slot: key },
        crate::shell::REOPEN_NOTICE_SECONDS,
        tx,
    );
}

/// Shows stopped slot `key` on the fullscreen Notebook: an editor holding its text that says why
/// its note could not take it.
pub(crate) fn show_unkept(state: &mut State, key: u64, tx: &mut Tx) {
    let Some(slot) = state.notebook.live.slots.get(&key) else {
        return;
    };
    let Link::Stopped { why, .. } = &slot.link else {
        return;
    };
    let home = slot.home.clone();
    let label = format_slot_label(slot);
    let mut open = Open::live(home, slot.path.clone(), &slot.client.text(), key);
    open.save.error = Some(unkept(&label, why));
    super::open_fullscreen(state, tx);
    super::io::leave_then(state, &SurfaceId::Fullscreen, tx, move |state, _| {
        if let Some(surface) = state.notebook.surface_mut(&SurfaceId::Fullscreen) {
            surface.load += 1;
            surface.backlinks = Backlinks::None;
            surface.show(open);
        }
    });
}

/// The note's file moved to `path`: the document, its rev and the editor stay.
fn renamed(state: &mut State, key: u64, path: String, tx: &mut Tx) {
    let updated = if let Some(slot) = state.notebook.live.slots.get_mut(&key) {
        match &mut slot.home {
            Home::Notebook(nb) => {
                if let Some(root) = nb {
                    slot.target_path = super::model::join_posix(root, &path);
                } else {
                    slot.target_path.clone_from(&path);
                }
                slot.path.clone_from(&path);
            }
            Home::Folder(root) => {
                slot.target_path.clone_from(&path);
                let prefix = format!("{}/", root.trim_end_matches('/'));
                slot.path = path.strip_prefix(&prefix).unwrap_or(&path).to_owned();
            }
            Home::Tile { root, .. } => {
                slot.target_path.clone_from(&path);
                let split = super::split_markdown_path(&path);
                if let Some(next_root) = split.root {
                    *root = next_root;
                }
                slot.path = split.path.unwrap_or(path);
            }
        }
        Some((slot.home.clone(), slot.path.clone()))
    } else {
        None
    };
    let Some((home, rel)) = updated else {
        return;
    };
    let Some(id) = shown(state).get(&key).cloned() else {
        return;
    };
    if let Some(open) = state.notebook.surface_mut(&id).and_then(Surface::open_mut) {
        open.home = home;
        open.path.clone_from(&rel);
    }
    super::io::remember_path(state, &id, &rel, tx);
}
