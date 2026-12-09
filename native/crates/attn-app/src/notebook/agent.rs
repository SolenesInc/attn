//! The agent a note talks to. Every editor names one in its status line, `→ <name>`: the session
//! an editor tile is bound to, or for the fullscreen notebook the session the window shows, until
//! the user picks another of the profile's live sessions. A comment on a selection goes to it as
//! one message, through the markdown tile's annotation send.

use attn_protocol::{DesktopUpdateTileMessage, MarkdownAnnotationAnchor, Session};
use attn_ui::Tokens;
use attn_ui::blocks::{Card, Inline, Standing};
use attn_ui::system::{
    Button, FieldState, Look, Radius, Size, Type, area_box, keycaps, keys_hint, raised, words,
};
use rune::{El, Key, KeyEvent, TextEdit, Tx, el};
use rune_kit::{Menu, MenuItem, Placement, TextArea};

use attn_client::Facts;

use super::model::{Draft, Notebook, Open, SurfaceId};
use super::{back_to_the_note, finder, view};
use crate::State;
use crate::action::Action;
use crate::keymap::Binding;
use crate::markdown::drafts::{Drafts, Review, Sent, Source, To};
use crate::markdown::sending::SENT_SECONDS;

const MENU_W: f32 = 260.0;
/// The chip gives a long session name this much of the status line, then cuts it.
const CHIP_MAX_W: f32 = 200.0;
/// How much of the passage the comment bar quotes.
const QUOTE_CHARS: usize = 48;

/// An editor's agent as the user left it.
#[derive(Default)]
pub(crate) struct Agent {
    /// The session picked here, until the tile's binding names it.
    picked: Option<String>,
    /// Owning `(profile_id, desktop_id)` for tile agents so deterministic tile IDs never leak
    /// retained comment drafts across profiles or sibling desktops.
    pub(crate) owner: Option<(String, String)>,
    menu: bool,
    notes: bool,
    /// Send found no agent: the batch goes once one is picked.
    waiting_send: bool,
    pub(crate) comment: Option<Comment>,
    pub(crate) sent: Option<Sent>,
}

/// A comment being written on a passage.
#[derive(Clone)]
pub(crate) struct Comment {
    pub(crate) range: std::ops::Range<usize>,
    anchor: MarkdownAnnotationAnchor,
    quote: String,
    pub(crate) words: TextEdit,
}

pub(super) fn of_selected_profile<'a>(facts: &'a Facts, session: &'a Session) -> bool {
    facts.profiles.selected.is_empty() || session.profile_id == facts.profiles.selected
}

/// Restores an inline comment popover when queuing a Collab thread fails before sequencing.
pub(crate) fn restore_comment(state: &mut State, id: &SurfaceId, comment: Comment) {
    if state.notebook.surface(id).is_none()
        || state
            .notebook
            .agents
            .get(id)
            .is_some_and(|a| a.comment.is_some())
    {
        return;
    }
    let range = comment.range.clone();
    if let Some(Draft::Note(editor)) = state
        .notebook
        .surface_mut(id)
        .and_then(|s| s.open_mut())
        .map(|o| &mut o.draft)
    {
        editor.margin.comment_range = Some(range);
        editor.doc.set_track_edits(true);
    }
    state.notebook.agents.entry(id.clone()).or_default().comment = Some(comment);
    state.notebook.revision += 1;
}

/// The session editor surface `id` talks to.
pub(crate) fn of<'a>(state: &'a State, id: &SurfaceId) -> Option<&'a Session> {
    session_of(&state.facts, &state.notebook, id, placed(state, id))
}

/// The session surface `id` talks to: the one picked here, else the one its place names.
fn session_of<'a>(
    facts: &'a Facts,
    notebook: &Notebook,
    id: &SurfaceId,
    placed: Option<String>,
) -> Option<&'a Session> {
    let picked = notebook.agents.get(id).and_then(|a| a.picked.clone());
    let session = picked.or(placed)?;
    facts
        .sessions
        .iter()
        .find(|s| s.id == session && of_selected_profile(facts, s))
}

pub(crate) fn open_file_uri(facts: &Facts, notebook: &Notebook, id: &SurfaceId) -> Option<String> {
    let open = notebook.surface(id)?.open()?;
    let (path, host) = super::doc_target_of(facts, open)?;
    Some(Source::File { path, host }.uri())
}

/// What the status line of surface `id` shows of its agent, whose place names `placed`.
pub(crate) fn shown(
    facts: &Facts,
    notebook: &Notebook,
    drafts: &Drafts,
    id: &SurfaceId,
    placed: Option<String>,
) -> Shown {
    let agent = notebook.agents.get(id);
    let pinned = notebook.surface(id).is_some_and(|s| s.pinned);
    let uri = open_file_uri(facts, notebook, id);
    let draft_count = if pinned {
        0
    } else {
        uri.as_deref()
            .and_then(|uri| drafts.get(uri))
            .map_or(0, |d| d.marks.len())
    };
    let name = if pinned && agent.is_none_or(|a| a.comment.is_none()) {
        None
    } else {
        session_of(facts, notebook, id, placed)
            .map(|s| crate::sidebar::model::display_name(s, &facts.harnesses))
    };
    Shown {
        uri,
        name,
        sent: agent.and_then(|a| a.sent.clone()),
        comment: agent.and_then(|a| a.comment.clone()),
        draft_count,
    }
}

/// What the status line of editor tile `tile`, bound to `bound`, shows of its agent.
pub(crate) fn shown_in_tile(
    facts: &Facts,
    notebook: &Notebook,
    drafts: &Drafts,
    tile: &str,
    bound: Option<&str>,
) -> Shown {
    shown(
        facts,
        notebook,
        drafts,
        &SurfaceId::Tile(tile.to_owned()),
        bound.map(str::to_owned),
    )
}

/// What the fullscreen notebook's status line shows of its agent.
pub(crate) fn shown_fullscreen(state: &State) -> Shown {
    let id = SurfaceId::Fullscreen;
    shown(
        &state.facts,
        &state.notebook,
        &state.drafts,
        &id,
        placed(state, &id),
    )
}

/// An editor's agent as its status line shows it.
#[derive(Clone, Default)]
pub(crate) struct Shown {
    pub(crate) uri: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) sent: Option<Sent>,
    pub(crate) comment: Option<Comment>,
    pub(crate) draft_count: usize,
}

/// The session the place of surface `id` names: a tile's binding, or the session the window
/// shows behind the fullscreen notebook.
fn placed(state: &State, id: &SurfaceId) -> Option<String> {
    match id {
        SurfaceId::Tile(tile) => bound(state, tile),
        SurfaceId::Fullscreen => crate::opener::behind_screen(state).map(|s| s.id.clone()),
    }
}

fn bound(state: &State, tile: &str) -> Option<String> {
    state
        .facts
        .desktops
        .iter()
        .find_map(|d| crate::desktop::tile_session(d, tile))
}

/// Forgets a pick the tile's binding now names, and a "Sent" whose time is up. True when one went.
pub(crate) fn follow(state: &mut State, now: f64) -> bool {
    let bindings: Vec<(SurfaceId, Option<String>)> = state
        .notebook
        .agents
        .keys()
        .filter_map(|id| match id {
            SurfaceId::Tile(tile) => Some((id.clone(), bound(state, tile))),
            SurfaceId::Fullscreen => None,
        })
        .collect();
    let mut changed = false;
    for (id, bound) in bindings {
        if let Some(agent) = state.notebook.agents.get_mut(&id)
            && agent.picked.is_some()
            && agent.picked == bound
        {
            agent.picked = None;
            changed = true;
        }
    }
    for agent in state.notebook.agents.values_mut() {
        if matches!(agent.sent, Some(Sent::Done { until, .. }) if until <= now) {
            agent.sent = None;
            changed = true;
        }
    }
    changed
}

/// The chip in the status line of surface `id`, naming its agent and sending its queued draft.
pub(crate) fn chip(
    id: &SurfaceId,
    shown: &Shown,
    (choose_chord, send_chord): (Option<&str>, Option<&str>),
    t: &Tokens,
) -> El {
    let name = shown.name.as_deref();
    let sent = shown.sent.as_ref();
    let count = shown.draft_count;
    let pressed = id.clone();
    let said = match name {
        Some(name) => format!("→ {name}"),
        None => "→ Choose an agent".to_owned(),
    };
    let help = match (name, choose_chord) {
        (Some(name), Some(chord)) => {
            format!("Annotations go to {name}. Change the agent ({chord})")
        }
        (Some(name), None) => format!("Annotations go to {name}. Change the agent"),
        (None, Some(chord)) => format!("Choose the agent annotations go to ({chord})"),
        (None, None) => "Choose the agent annotations go to".to_owned(),
    };
    let label = match name {
        Some(name) => format!("Agent: {name}"),
        None => "Agent: none".to_owned(),
    };
    let ink = if name.is_some() {
        t.text_secondary
    } else {
        t.accent
    };
    let chip = words(said, Type::Small, ink)
        .single_line()
        .truncate()
        .max_w(CHIP_MAX_W)
        .key(view::key(id, "agent"))
        .role("button")
        .label(label)
        .description(help)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| open_menu(state, &pressed, tx));
    let notes_button = (count > 0).then(|| {
        let notes_id = id.clone();
        El::from(
            Button::new(format!("Notes {count}"))
                .size(Size::Compact)
                .look(Look::Quiet)
                .help("Show or remove queued annotations")
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    toggle_notes_menu(state, &notes_id, tx)
                })
                .build(t)
                .key(view::key(id, "notes")),
        )
        .label(format!("Notes {count}"))
    });
    let send_button = (count > 0 && !matches!(sent, Some(Sent::Sending))).then(|| {
        let send_id = id.clone();
        let send_label = match name {
            Some(name) => format!("Send {count} to {name}"),
            None => format!("Send {count}"),
        };
        let send_help = match send_chord {
            Some(chord) => format!("{send_label} ({chord})"),
            None => send_label.clone(),
        };
        let mut button = Button::new(format!("Send {count}"))
            .size(Size::Compact)
            .look(Look::Primary)
            .help(send_help)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| send_draft(state, &send_id, tx));
        if let Some(chord) = send_chord {
            button = button.trailing(keycaps([chord], t));
        }
        El::from(button.build(t).key(view::key(id, "send"))).label(send_label)
    });
    let status = sent.map(|sent| match sent {
        Sent::Sending => ("Sending…".to_owned(), t.text_tertiary),
        Sent::Done { .. } => ("Sent ✓".to_owned(), t.success),
        Sent::Skipped => ("Waiting for approval — not sent".to_owned(), t.warning),
        Sent::Warning(why) | Sent::Failed(why) => (why.clone(), t.warning),
    });
    Inline::joined()
        .children(notes_button)
        .children(send_button)
        .child(chip)
        .children(status.map(|(said, ink)| {
            words(said, Type::Small, ink)
                .key(view::key(id, "agent.sent"))
                .role("status")
        }))
}

pub(crate) fn is_send_key(state: &State, ev: &KeyEvent, tx: &Tx) -> bool {
    matches!(
        state.keymap.binding(&Action::MarkdownSendAnnotations),
        Some(Binding::Chord(chord)) if state.keymap.matches(&chord, ev, tx)
    )
}

/// Sends the annotation draft of the active notebook surface, if one holds the keyboard.
pub(crate) fn send_active(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = keyed(state, tx) else {
        return false;
    };
    if super::collab::is_active_on(state, &id) {
        let has_drafts = state
            .notebook
            .surface(&id)
            .and_then(|s| s.open())
            .is_some_and(|o| match &o.draft {
                Draft::Note(editor) => editor.margin.pending_draft_count() > 0,
                Draft::Field(_) => false,
            });
        if has_drafts {
            super::collab::publish_drafts(state, &id, tx);
        }
        return true;
    }
    if let SurfaceId::Tile(tile) = &id
        && state.notebook.surface(&id).is_some_and(|s| s.pinned)
    {
        crate::markdown::sending::send(state, tile, tx);
        return true;
    }
    let has_marks = open_file_uri(&state.facts, &state.notebook, &id)
        .and_then(|uri| state.drafts.get(&uri))
        .is_some_and(|d| !d.marks.is_empty());
    if !has_marks {
        return true;
    }
    send_draft(state, &id, tx);
    true
}

/// The notebook surface a key acts on: the one holding the keyboard, else the one the window
/// acts on.
fn keyed(state: &State, tx: &Tx) -> Option<SurfaceId> {
    let focused = tx.focused().and_then(|f| f.strip_prefix("notebook."));
    let in_focus = focused.map(|rest| match rest.strip_prefix("tile.") {
        Some(tile) => SurfaceId::Tile(tile.split('.').next().unwrap_or_default().to_owned()),
        None => SurfaceId::Fullscreen,
    });
    in_focus
        .filter(|id| state.notebook.surface(id).is_some())
        .or_else(|| finder::active_surface(state))
}

/// The key that lists the sessions: the list of the notebook the keys act on opens.
pub(crate) fn choose(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) =
        keyed(state, tx).filter(|id| state.notebook.surface(id).is_some_and(|s| !s.pinned))
    else {
        return false;
    };
    open_menu(state, &id, tx);
    true
}

fn open_menu(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    agent.menu = true;
    agent.notes = false;
    state.notebook.revision += 1;
    tx.focus_when_shown(format!("{}-menu", view::key(id, "agent.menu")), false);
}

fn toggle_notes_menu(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    agent.notes = !agent.notes;
    if agent.notes {
        agent.menu = false;
        tx.focus_when_shown(format!("{}-menu", view::key(id, "notes.menu")), false);
    } else {
        back_to_the_note(state, &view::key(id, "editor"), tx);
    }
    state.notebook.revision += 1;
}

fn close_notes_menu(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(agent) = state.notebook.agents.get_mut(id) else {
        return;
    };
    agent.notes = false;
    state.notebook.revision += 1;
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

pub(crate) fn remove_marks(state: &mut State, id: &SurfaceId, mark_ids: &[String], tx: &mut Tx) {
    let Some(uri) = open_file_uri(&state.facts, &state.notebook, id) else {
        return;
    };
    let now = tx.clock();
    let mut removed = false;
    if let Some(draft) = state.drafts.get_mut(&uri) {
        let before = draft.marks.len();
        draft
            .marks
            .retain(|m| !mark_ids.iter().any(|id| id == &m.id));
        if draft.marks.len() != before {
            draft.changed(now);
            removed = true;
        }
    }
    if removed {
        state.drafts.revision += 1;
        crate::markdown::drafts::save_now(state, &uri, tx);
    }
    let empty = state.drafts.get(&uri).is_none_or(|d| d.marks.is_empty());
    if empty && let Some(agent) = state.notebook.agents.get_mut(id) {
        agent.notes = false;
    }
    let notes_open = state.notebook.agents.get(id).is_some_and(|a| a.notes);
    if let Some(Draft::Note(editor)) = state
        .notebook
        .surface_mut(id)
        .and_then(|s| s.open_mut())
        .map(|o| &mut o.draft)
    {
        editor.margin.control_focused = false;
    }
    state.notebook.revision += 1;
    if !notes_open {
        back_to_the_note(state, &view::key(id, "editor"), tx);
    }
}

fn close_menu(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(agent) = state.notebook.agents.get_mut(id) else {
        return;
    };
    agent.menu = false;
    agent.waiting_send = false;
    state.notebook.revision += 1;
    match agent.comment.as_mut() {
        Some(_) => tx.focus(view::key(id, "comment.field"), false),
        None => back_to_the_note(state, &view::key(id, "editor"), tx),
    }
}

/// Makes `session` the agent of surface `id`: a tile is bound to it, and a batch waiting for an
/// agent goes.
fn pick(state: &mut State, id: &SurfaceId, session: &str, tx: &mut Tx) {
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    agent.picked = Some(session.to_owned());
    agent.menu = false;
    agent.sent = None;
    let waiting = std::mem::take(&mut agent.waiting_send);
    state.notebook.revision += 1;
    if let SurfaceId::Tile(tile) = id
        && let Some(desktop_id) = state
            .facts
            .desktops
            .iter()
            .find(|d| d.leaves().iter().any(|l| l.id == *tile))
            .map(|d| d.id.clone())
    {
        let (tile_id, session_id) = (tile.clone(), session.to_owned());
        state.ask(
            move |request_id| DesktopUpdateTileMessage {
                request_id,
                desktop_id,
                tile_id,
                tile_session_id: Some(session_id),
                ..DesktopUpdateTileMessage::new()
            },
            |_, _, _| {},
            tx,
        );
    }
    match waiting {
        true => send_draft(state, id, tx),
        false
            if state
                .notebook
                .agents
                .get(id)
                .is_some_and(|a| a.comment.is_some()) =>
        {
            tx.focus(view::key(id, "comment.field"), false)
        }
        false => back_to_the_note(state, &view::key(id, "editor"), tx),
    }
}

/// The comment key: the comment bar opens on the selection of the notebook the keys act on.
pub(crate) fn comment(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = keyed(state, tx) else {
        return false;
    };
    start(state, &id, tx)
}

/// Opens the comment bar of surface `id` on its note's selection. False when nothing is
/// selected.
pub(crate) fn start(state: &mut State, id: &SurfaceId, tx: &mut Tx) -> bool {
    let Some(Draft::Note(editor)) = state
        .notebook
        .surface_mut(id)
        .and_then(|s| s.open_mut())
        .map(|o| &mut o.draft)
    else {
        return false;
    };
    let Some(range) = super::editor::margin::selected_range(editor) else {
        return false;
    };
    editor.margin.menu = None;
    editor.margin.control_focused = false;
    let text = editor.doc.text();
    let quote = quoted(text.get(range.clone()).unwrap_or_default());
    let Some(anchor) = crate::markdown::anchor_in(&text, range.clone()) else {
        return false;
    };
    editor.margin.comment_range = Some(range.clone());
    editor.doc.set_track_edits(true);
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    agent.comment = Some(Comment {
        range,
        anchor,
        quote,
        words: TextEdit::default(),
    });
    agent.menu = false;
    agent.notes = false;
    agent.sent = None;
    state.notebook.revision += 1;
    tx.focus_when_shown(view::key(id, "comment.field"), false);
    true
}

pub(crate) fn queue_mark(
    state: &mut State,
    id: &SurfaceId,
    saying: crate::markdown::marks::Saying,
    tx: &mut Tx,
) {
    let file = state
        .notebook
        .surface(id)
        .and_then(|s| s.open())
        .and_then(|open| file_of(state, open));
    let Some(Draft::Note(editor)) = state
        .notebook
        .surface_mut(id)
        .and_then(|s| s.open_mut())
        .map(|o| &mut o.draft)
    else {
        return;
    };
    editor.margin.menu = None;
    editor.margin.control_focused = false;
    let Some(range) = super::editor::margin::selected_range(editor) else {
        back_to_the_note(state, &view::key(id, "editor"), tx);
        return;
    };
    let text = editor.doc.text();
    let end = editor.doc.pos(range.end);
    let collab = editor.margin.collab_active();
    let quote = text.get(range.clone()).unwrap_or_default().to_owned();
    if collab {
        editor.clear_table_cell_selection();
        if !editor.table_grid_active() {
            editor.move_to(end, false);
        }
        let note = match &saying {
            crate::markdown::marks::Saying::Deletion => "Delete this passage.".to_owned(),
            crate::markdown::marks::Saying::Label(label_id) => {
                crate::annotations::label_by_id(label_id)
                    .map_or_else(|| (*label_id).to_owned(), |label| label.text.to_owned())
            }
            crate::markdown::marks::Saying::Comment(text) => text.clone(),
        };
        super::collab::open_thread(
            state,
            id,
            range,
            quote,
            note,
            super::collab::OpenRestore::None,
            tx,
        );
        back_to_the_note(state, &view::key(id, "editor"), tx);
        return;
    }
    let Some(file) = file else {
        back_to_the_note(state, &view::key(id, "editor"), tx);
        return;
    };
    let Some(anchor) = crate::markdown::anchor_in(&text, range.clone()) else {
        back_to_the_note(state, &view::key(id, "editor"), tx);
        return;
    };
    editor.clear_table_cell_selection();
    if !editor.table_grid_active() {
        editor.move_to(end, false);
    }
    let mark = crate::markdown::marks::new_mark(anchor, saying, state.wall_ms());
    if let Some(agent) = state.notebook.agents.get_mut(id) {
        agent.sent = None;
    }
    persist_mark(state, id, file, mark, None, tx);
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

fn persist_mark(
    state: &mut State,
    id: &SurfaceId,
    source: Source,
    mark: attn_protocol::MarkdownAnnotation,
    restore: Option<Comment>,
    tx: &mut Tx,
) {
    let answered = id.clone();
    crate::markdown::drafts::add_mark(
        state,
        source,
        mark,
        move |state, result, tx| {
            let Err(why) = result else {
                state.notebook.revision += 1;
                return;
            };
            let unpinned_open = state.notebook.surface(&answered).is_some_and(|s| !s.pinned);
            let mut restored_range = None;
            if unpinned_open {
                let agent = state.notebook.agents.entry(answered.clone()).or_default();
                if agent.comment.is_none() {
                    restored_range = restore.as_ref().map(|c| c.range.clone());
                    agent.comment = restore;
                }
                agent.sent = Some(Sent::Failed(why));
            } else {
                if let Some(agent) = state.notebook.agents.get_mut(&answered) {
                    if agent.comment.is_none() {
                        restored_range = restore.as_ref().map(|c| c.range.clone());
                        agent.comment = restore;
                    }
                    agent.sent = Some(Sent::Failed(why.clone()));
                }
                state.window.notify(why, tx);
            }
            if let Some(range) = restored_range
                && let Some(Draft::Note(editor)) = state
                    .notebook
                    .surface_mut(&answered)
                    .and_then(|s| s.open_mut())
                    .map(|o| &mut o.draft)
            {
                editor.margin.comment_range = Some(range);
                editor.doc.set_track_edits(true);
            }
            state.notebook.revision += 1;
        },
        tx,
    );
}

/// Forgets the agent state of surface `id`, which is leaving.
pub(crate) fn forget(state: &mut State, id: &SurfaceId, _tx: &mut Tx) {
    state.notebook.agents.remove(id);
}

/// Closes transient menus on surface `id` when switching away to another desktop while keeping any
/// in-progress comment draft intact, recording its owning `(profile_id, desktop_id)`.
pub(crate) fn hide_popovers(state: &mut State, id: &SurfaceId, owner: Option<(String, String)>) {
    if let Some(agent) = state.notebook.agents.get_mut(id) {
        agent.menu = false;
        agent.notes = false;
        agent.waiting_send = false;
        if owner.is_some() {
            agent.owner = owner;
        }
    }
}

/// The passage as the bar quotes it: on one line, cut at about `QUOTE_CHARS`.
pub(super) fn quoted(passage: &str) -> String {
    let flat = passage.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(QUOTE_CHARS) {
        Some((at, _)) => format!("{}…", &flat[..at]),
        None => flat,
    }
}

/// The file source surface `id`'s note lives at (local or on an outpost).
fn file_of(state: &State, open: &Open) -> Option<Source> {
    let (path, host) = super::doc_target_of(&state.facts, open)?;
    Some(Source::File { path, host })
}

/// Saves the comment of surface `id` into the note's batch annotation draft without sending.
fn save_comment(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let file = state
        .notebook
        .surface(id)
        .and_then(|s| s.open())
        .and_then(|open| file_of(state, open));
    let collab_now = super::collab::is_active_on(state, id);
    let Some(agent) = state.notebook.agents.get_mut(id) else {
        return;
    };
    let Some(comment) = agent.comment.as_mut() else {
        return;
    };
    let said = comment.words.text.trim().to_owned();
    if said.is_empty() {
        return;
    }
    if !collab_now && file.is_none() {
        return;
    }
    let mut written = agent.comment.take().expect("found above");
    agent.sent = None;
    let mut collab = collab_now;
    let mut quote = written.anchor.exact.clone();
    if let Some(Draft::Note(editor)) = state
        .notebook
        .surface_mut(id)
        .and_then(|s| s.open_mut())
        .map(|o| &mut o.draft)
    {
        collab = editor.margin.collab_active();
        if let Some(range) = editor.margin.comment_range.take() {
            written.range = range;
        }
        if collab && let Some(live_quote) = editor.doc.text().get(written.range.clone()) {
            quote = live_quote.to_owned();
        }
        editor.clear_table_cell_selection();
        let (a, b) = editor.doc.range();
        if a != b && !editor.table_grid_active() {
            editor.move_to(b, false);
        }
    }
    if collab {
        let range = written.range.clone();
        super::collab::open_thread(
            state,
            id,
            range,
            quote,
            said,
            super::collab::OpenRestore::Comment(Box::new(written)),
            tx,
        );
        back_to_the_note(state, &view::key(id, "editor"), tx);
        return;
    }
    let Some(file) = file else {
        restore_comment(state, id, written);
        return;
    };
    let mark = crate::markdown::comment(written.anchor.clone(), said, state.wall_ms());
    persist_mark(state, id, file, mark, Some(written), tx);
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

/// Sends surface `id`'s queued annotation draft to its agent; with none, opens the session menu.
pub(crate) fn send_draft(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(uri) = open_file_uri(&state.facts, &state.notebook, id) else {
        return;
    };
    if state.drafts.get(&uri).is_none_or(|d| d.marks.is_empty()) {
        return;
    }
    let to = of(state, id).map(|s| s.id.clone());
    let Some(to) = to else {
        state
            .notebook
            .agents
            .entry(id.clone())
            .or_default()
            .waiting_send = true;
        open_menu(state, id, tx);
        return;
    };
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    agent.waiting_send = false;
    agent.notes = false;
    agent.sent = Some(Sent::Sending);
    state.notebook.revision += 1;
    let answered = id.clone();
    crate::markdown::drafts::submit_review(
        state,
        &uri,
        To::Session(to),
        Review::default(),
        move |state, sent, tx| {
            let sent = match sent {
                Sent::Done { noted, kept, .. } => {
                    let until = tx.clock() + SENT_SECONDS;
                    tx.wake_at(until);
                    Sent::Done { noted, kept, until }
                }
                other => other,
            };
            if let Some(agent) = state.notebook.agents.get_mut(&answered) {
                agent.sent = Some(sent);
                state.notebook.revision += 1;
            }
        },
        tx,
    );
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

fn cancel(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    if let Some(agent) = state.notebook.agents.get_mut(id) {
        agent.comment = None;
        agent.menu = false;
    }
    if let Some(Draft::Note(editor)) = state
        .notebook
        .surface_mut(id)
        .and_then(|s| s.open_mut())
        .map(|o| &mut o.draft)
    {
        editor.margin.comment_range = None;
    }
    state.notebook.revision += 1;
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

/// The inline floating comment popover of surface `id`, anchored directly beside its passage.
pub(crate) fn popover(id: &SurfaceId, comment: &Comment, name: Option<&str>, t: &Tokens) -> El {
    let (edited, keyed, card_keyed, saved, cancelled, outside) = (
        id.clone(),
        id.clone(),
        id.clone(),
        id.clone(),
        id.clone(),
        id.clone(),
    );
    let to = match name {
        Some(name) => format!("Comment to {name} on “{}”", comment.quote),
        None => format!("Comment on “{}”", comment.quote),
    };
    let field = El::from(area_box(
        TextArea::new(&comment.words)
            .key(view::key(id, "comment.field"))
            .label(to.clone())
            .placeholder("Write a comment…")
            .auto_grow(3, 10)
            .on_edit(move |state: &mut State| {
                let notebook = &mut state.notebook;
                match notebook
                    .agents
                    .get_mut(&edited)
                    .and_then(|a| a.comment.as_mut())
                {
                    Some(comment) => &mut comment.words,
                    None => {
                        notebook.closed_input = TextEdit::default();
                        &mut notebook.closed_input
                    }
                }
            })
            .on_change(|state: &mut State, _: &mut Tx| state.notebook.revision += 1)
            .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                bar_key(state, &keyed, ev, tx)
            }),
        FieldState::Ready,
        t,
    ))
    .w_full()
    .min_w(0.0);
    let cancel_btn = Button::new("Cancel")
        .size(Size::Compact)
        .look(Look::Quiet)
        .trailing(keycaps(["Esc"], t))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| cancel(state, &cancelled, tx))
        .build(t)
        .key(view::key(id, "comment.cancel"));
    let add_btn = Button::new("Add note")
        .size(Size::Compact)
        .look(Look::Primary)
        .disabled(comment.words.text.trim().is_empty())
        .trailing(keycaps(["⏎"], t))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| save_comment(state, &saved, tx))
        .build(t)
        .key(view::key(id, "comment.add"));
    let card = Card::new(view::key(id, "comment"))
        .standing(Standing::Picked)
        .push(
            words(to, Type::Small, t.text_secondary)
                .single_line()
                .truncate(),
        )
        .push(field)
        .push(
            Inline::tight()
                .w_full()
                .items_center()
                .child(keys_hint(["⇧", "↵"], "new line", t))
                .child(el().grow(1.0))
                .child(El::from(cancel_btn))
                .child(El::from(add_btn)),
        )
        .build(t)
        .w_full()
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
            if plain && matches!(ev.key, Key::Escape) {
                cancel(state, &card_keyed, tx);
                return true;
            }
            false
        })
        .on_press_outside(move |state: &mut State, tx: &mut Tx| {
            let empty = state
                .notebook
                .agents
                .get(&outside)
                .and_then(|a| a.comment.as_ref())
                .is_some_and(|c| c.words.text.trim().is_empty());
            if empty {
                cancel(state, &outside, tx);
            }
        });
    raised(card, Radius::Card, t)
}

fn bar_key(state: &mut State, id: &SurfaceId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
    let submit = (ev.mods.cmd || ev.mods.ctrl) && !ev.mods.alt && !ev.mods.shift;
    match &ev.key {
        Key::Enter if plain || submit => save_comment(state, id, tx),
        Key::Escape if plain => cancel(state, id, tx),
        _ => return false,
    }
    true
}

/// The sessions list of each editor that has it open, for the window's layers.
pub(crate) fn menus(state: &State, t: &Tokens) -> Vec<El> {
    let mut layer = Vec::new();
    for (id, agent) in &state.notebook.agents {
        let Some(surface) = state.notebook.surface(id) else {
            continue;
        };
        if surface.pinned {
            continue;
        }
        if agent.notes
            && let Some(uri) = open_file_uri(&state.facts, &state.notebook, id)
            && let Some(draft) = state.drafts.get(&uri)
            && !draft.marks.is_empty()
        {
            let mut marks = draft.marks.clone();
            crate::markdown::marks::reading_order(&mut marks);
            let all_ids: Vec<String> = marks.iter().map(|m| m.id.clone()).collect();
            let mut menu = Menu::new(view::key(id, "notes.menu"))
                .anchor(view::key(id, "notes"))
                .placement(Placement::TopStart)
                .min_width(MENU_W)
                .label("Queued annotations")
                .open(true)
                .on_close_tx({
                    let closed = id.clone();
                    move |state: &mut State, tx: &mut Tx| close_notes_menu(state, &closed, tx)
                });
            for mark in marks {
                let target = id.clone();
                let mark_id = mark.id.clone();
                let said = mark.text.as_deref().unwrap_or("").trim();
                let label = crate::markdown::marks::label_text(&mark);
                let text = match (
                    mark.r#type == "deletion",
                    label.as_deref(),
                    mark.anchor.as_ref().map(|a| quoted(&a.exact)),
                    said.is_empty(),
                ) {
                    (true, _, Some(q), _) => format!("Remove deletion “{q}”"),
                    (true, _, None, _) => "Remove deletion".to_owned(),
                    (false, Some(l), Some(q), true) => format!("Remove {l} — “{q}”"),
                    (false, Some(l), Some(q), false) => {
                        format!("Remove {l} — “{q}”: {}", quoted(said))
                    }
                    (false, Some(l), None, _) => format!("Remove {l}"),
                    (false, None, Some(q), false) => format!("Remove “{q}”: {}", quoted(said)),
                    (false, None, Some(q), true) => format!("Remove “{q}”"),
                    (false, None, None, false) => format!("Remove note: {}", quoted(said)),
                    (false, None, None, true) => "Remove note".to_owned(),
                };
                menu = menu.item(
                    MenuItem::new(text)
                        .key(view::key(id, &format!("notes.remove.{}", mark.id)))
                        .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                            remove_marks(state, &target, std::slice::from_ref(&mark_id), tx)
                        }),
                );
            }
            let clear_target = id.clone();
            menu = menu.item(
                MenuItem::new("Clear all")
                    .key(view::key(id, "notes.clear"))
                    .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                        remove_marks(state, &clear_target, &all_ids, tx)
                    }),
            );
            menu.build(attn_ui::kit(t), &mut layer);
        }
        if !agent.menu {
            continue;
        }
        let current = of(state, id).map(|s| s.id.clone());
        let visible: Vec<&Session> = state
            .facts
            .sessions
            .iter()
            .filter(|s| of_selected_profile(&state.facts, s))
            .collect();
        let empty = visible.is_empty();
        let items = visible.into_iter().map(|s| {
            let (chosen, session) = (id.clone(), s.id.clone());
            MenuItem::new(crate::sidebar::model::display_name(
                s,
                &state.facts.harnesses,
            ))
            .key(view::key(id, &format!("agent.session.{}", s.id)))
            .checked(current.as_deref() == Some(s.id.as_str()))
            .on_select_tx(move |state: &mut State, tx: &mut Tx| pick(state, &chosen, &session, tx))
        });
        let none = empty.then(|| {
            MenuItem::new("No live sessions")
                .key(view::key(id, "agent.none"))
                .disabled(true)
        });
        let closed = id.clone();
        let menu = items.chain(none).fold(
            Menu::new(view::key(id, "agent.menu"))
                .anchor(view::key(id, "agent"))
                .placement(Placement::TopStart)
                .min_width(MENU_W)
                .label("Send comments to")
                .open(true)
                .on_close_tx(move |state: &mut State, tx: &mut Tx| close_menu(state, &closed, tx)),
            Menu::item,
        );
        menu.build(attn_ui::kit(t), &mut layer);
    }
    layer
}
