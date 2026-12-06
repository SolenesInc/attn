//! The agent a note talks to. Every editor names one in its status line, `→ <name>`: the session
//! an editor tile is bound to, or for the fullscreen notebook the session the window shows, until
//! the user picks another of the profile's live sessions. A comment on a selection goes to it as
//! one message, through the markdown tile's annotation send.

use attn_protocol::{DesktopUpdateTileMessage, MarkdownAnnotationAnchor, Session};
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Stack};
use attn_ui::system::{Type, keycaps, words};
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use rune_kit::{Menu, MenuItem, Placement, TextInput};

use attn_client::Facts;

use super::model::{Draft, Home, Notebook, Open, SurfaceId};
use super::{back_to_the_note, finder, view};
use crate::State;
use crate::markdown::drafts::{Sent, Source, To};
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
    menu: bool,
    pub(crate) comment: Option<Comment>,
    pub(crate) sent: Option<Sent>,
}

/// A comment being written on a passage.
#[derive(Clone)]
pub(crate) struct Comment {
    anchor: MarkdownAnnotationAnchor,
    quote: String,
    pub(crate) words: TextEdit,
    /// Enter found no agent: the comment goes once one is picked.
    waiting: bool,
    /// The mark an earlier send left in the draft, which sending again replaces.
    mark: Option<String>,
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
    facts.sessions.iter().find(|s| s.id == session)
}

/// What the status line of surface `id` shows of its agent, whose place names `placed`.
pub(crate) fn shown(
    facts: &Facts,
    notebook: &Notebook,
    id: &SurfaceId,
    placed: Option<String>,
) -> Shown {
    let agent = notebook.agents.get(id);
    Shown {
        name: session_of(facts, notebook, id, placed)
            .map(|s| crate::sidebar::model::display_name(s, &facts.harnesses)),
        sent: agent.and_then(|a| a.sent.clone()),
        comment: agent.and_then(|a| a.comment.clone()),
    }
}

/// What the status line of editor tile `tile`, bound to `bound`, shows of its agent.
pub(crate) fn shown_in_tile(
    facts: &Facts,
    notebook: &Notebook,
    tile: &str,
    bound: Option<&str>,
) -> Shown {
    shown(
        facts,
        notebook,
        &SurfaceId::Tile(tile.to_owned()),
        bound.map(str::to_owned),
    )
}

/// What the fullscreen notebook's status line shows of its agent.
pub(crate) fn shown_fullscreen(state: &State) -> Shown {
    let id = SurfaceId::Fullscreen;
    shown(&state.facts, &state.notebook, &id, placed(state, &id))
}

/// An editor's agent as its status line shows it.
#[derive(Clone, Default)]
pub(crate) struct Shown {
    pub(crate) name: Option<String>,
    pub(crate) sent: Option<Sent>,
    pub(crate) comment: Option<Comment>,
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

/// The chip in the status line of surface `id`, naming its agent.
pub(crate) fn chip(
    id: &SurfaceId,
    name: Option<&str>,
    sent: Option<&Sent>,
    chord: Option<&str>,
    t: &Tokens,
) -> El {
    let pressed = id.clone();
    let said = match name {
        Some(name) => format!("→ {name}"),
        None => "→ Choose an agent".to_owned(),
    };
    let help = match (name, chord) {
        (Some(name), Some(chord)) => format!("Comments go to {name}. Change the agent ({chord})"),
        (Some(name), None) => format!("Comments go to {name}. Change the agent"),
        (None, Some(chord)) => format!("Choose the agent comments go to ({chord})"),
        (None, None) => "Choose the agent comments go to".to_owned(),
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
    let status = sent.map(|sent| match sent {
        Sent::Sending => ("Sending…".to_owned(), t.text_tertiary),
        Sent::Done { .. } => ("Sent ✓".to_owned(), t.success),
        Sent::Skipped => ("Waiting for approval — not sent".to_owned(), t.warning),
        Sent::Warning(why) | Sent::Failed(why) => (why.clone(), t.warning),
    });
    Inline::joined()
        .child(chip)
        .children(status.map(|(said, ink)| {
            words(said, Type::Small, ink)
                .key(view::key(id, "agent.sent"))
                .role("status")
        }))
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
        .or_else(|| finder::target(state))
}

/// The key that lists the sessions: the list of the notebook the keys act on opens.
pub(crate) fn choose(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = keyed(state, tx) else {
        return false;
    };
    open_menu(state, &id, tx);
    true
}

fn open_menu(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    state.notebook.agents.entry(id.clone()).or_default().menu = true;
    state.notebook.revision += 1;
    tx.focus_when_shown(format!("{}-menu", view::key(id, "agent.menu")), false);
}

fn close_menu(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(agent) = state.notebook.agents.get_mut(id) else {
        return;
    };
    agent.menu = false;
    state.notebook.revision += 1;
    match agent.comment.as_mut() {
        Some(comment) => {
            comment.waiting = false;
            tx.focus(view::key(id, "comment.field"), false);
        }
        None => back_to_the_note(state, &view::key(id, "editor"), tx),
    }
}

/// Makes `session` the agent of surface `id`: a tile is bound to it, and a comment waiting for
/// an agent goes.
fn pick(state: &mut State, id: &SurfaceId, session: &str, tx: &mut Tx) {
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    agent.picked = Some(session.to_owned());
    agent.menu = false;
    agent.sent = None;
    let waiting = agent.comment.as_ref().is_some_and(|c| c.waiting);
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
        true => send(state, id, tx),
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
        .surface(id)
        .and_then(|s| s.open())
        .map(|o| &o.draft)
    else {
        return false;
    };
    let (a, b) = editor.doc.range();
    let range = editor.doc.offset(a)..editor.doc.offset(b);
    if range.is_empty() {
        return false;
    }
    let text = editor.doc.text();
    let quote = quoted(text.get(range.clone()).unwrap_or_default());
    let Some(anchor) = crate::markdown::anchor_in(&text, range) else {
        return false;
    };
    let agent = state.notebook.agents.entry(id.clone()).or_default();
    let held = agent.comment.take().and_then(|c| c.mark);
    agent.comment = Some(Comment {
        anchor,
        quote,
        words: TextEdit::default(),
        waiting: false,
        mark: None,
    });
    agent.menu = false;
    agent.sent = None;
    drop_held(state, id, held, tx);
    state.notebook.revision += 1;
    tx.focus_when_shown(view::key(id, "comment.field"), false);
    true
}

/// Forgets the agent state of surface `id`, which is leaving, taking a held comment out of
/// the note's draft with it.
pub(crate) fn forget(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let held = state
        .notebook
        .agents
        .remove(id)
        .and_then(|agent| agent.comment)
        .and_then(|c| c.mark);
    drop_held(state, id, held, tx);
}

/// A comment held back from its agent leaves the note's draft with its bar, so it never goes
/// out with a later comment.
fn drop_held(state: &mut State, id: &SurfaceId, mark: Option<String>, tx: &mut Tx) {
    let file = state
        .notebook
        .surface(id)
        .and_then(|s| s.open())
        .and_then(|open| file_of(state, open));
    if let (Some(mark), Some(path)) = (mark, file) {
        crate::markdown::drafts::drop_mark(state, Source::File { path, host: None }, mark, tx);
    }
}

/// The passage as the bar quotes it: on one line, cut at about `QUOTE_CHARS`.
fn quoted(passage: &str) -> String {
    let flat = passage.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(QUOTE_CHARS) {
        Some((at, _)) => format!("{}…", &flat[..at]),
        None => flat,
    }
}

/// The file surface `id`'s note is, on this machine.
fn file_of(state: &State, open: &Open) -> Option<String> {
    let root = match &open.home {
        Home::Folder(root) => Some(root.clone()),
        Home::Notebook(root) => root.clone().or_else(|| super::notebook_root(state)),
    }?;
    Some(format!("{}/{}", root.trim_end_matches('/'), open.path))
}

/// Sends the comment of surface `id` to its agent; with none, the sessions list opens first.
fn send(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let to = of(state, id).map(|s| s.id.clone());
    let file = state
        .notebook
        .surface(id)
        .and_then(|s| s.open())
        .and_then(|open| file_of(state, open));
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
    let Some(to) = to else {
        comment.waiting = true;
        open_menu(state, id, tx);
        return;
    };
    let Some(file) = file else {
        return;
    };
    let written = agent.comment.take().expect("found above");
    agent.sent = Some(Sent::Sending);
    let mut mark = crate::markdown::comment(written.anchor.clone(), said, state.wall_ms());
    if let Some(earlier) = &written.mark {
        mark.id = earlier.clone();
    }
    let kept = Comment {
        mark: Some(mark.id.clone()),
        ..written
    };
    let answered = id.clone();
    crate::markdown::drafts::send_mark(
        state,
        Source::File {
            path: file,
            host: None,
        },
        mark,
        To::Session(to),
        move |state, sent, tx| {
            let sent = match sent {
                Sent::Done { noted, kept, .. } => {
                    let until = tx.clock() + SENT_SECONDS;
                    tx.wake_at(until);
                    Sent::Done { noted, kept, until }
                }
                other => other,
            };
            let Some(agent) = state.notebook.agents.get_mut(&answered) else {
                return;
            };
            if matches!(sent, Sent::Failed(_) | Sent::Skipped) && agent.comment.is_none() {
                agent.comment = Some(Comment {
                    waiting: false,
                    ..kept
                });
            }
            agent.sent = Some(sent);
            state.notebook.revision += 1;
        },
        tx,
    );
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

fn cancel(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let held = state.notebook.agents.get_mut(id).and_then(|agent| {
        agent.menu = false;
        agent.comment.take().and_then(|c| c.mark)
    });
    drop_held(state, id, held, tx);
    state.notebook.revision += 1;
    back_to_the_note(state, &view::key(id, "editor"), tx);
}

/// The comment bar of surface `id`, over its status line.
pub(crate) fn bar(id: &SurfaceId, comment: &Comment, name: Option<&str>, t: &Tokens) -> El {
    let (edited, keyed) = (id.clone(), id.clone());
    let to = match name {
        Some(name) => format!("Comment to {name} on “{}”", comment.quote),
        None => format!("Comment on “{}”", comment.quote),
    };
    let field = TextInput::new(&comment.words)
        .key(view::key(id, "comment.field"))
        .label(to.clone())
        .placeholder("Write a comment…")
        .on_edit(move |state: &mut State| {
            &mut state
                .notebook
                .agents
                .get_mut(&edited)
                .and_then(|a| a.comment.as_mut())
                .expect("the comment bar shows")
                .words
        })
        .on_change(|state: &mut State, _: &mut Tx| state.notebook.revision += 1)
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| bar_key(state, &keyed, ev, tx))
        .build(attn_ui::kit(t));
    Stack::tight()
        .key(view::key(id, "comment"))
        .w_full()
        .child(
            words(to, Type::Small, t.text_secondary)
                .single_line()
                .truncate(),
        )
        .child(field)
        .child(
            Inline::tight()
                .child(keycaps(["⏎"], t))
                .child(words("send", Type::Small, t.text_tertiary))
                .child(keycaps(["Esc"], t))
                .child(words("cancel", Type::Small, t.text_tertiary))
                .a11y_hidden(),
        )
}

fn bar_key(state: &mut State, id: &SurfaceId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
    match &ev.key {
        Key::Enter if plain => send(state, id, tx),
        Key::Escape if plain => cancel(state, id, tx),
        _ => return false,
    }
    true
}

/// The sessions list of each editor that has it open, for the window's layers.
pub(crate) fn menus(state: &State, t: &Tokens) -> Vec<El> {
    let mut layer = Vec::new();
    for (id, agent) in &state.notebook.agents {
        if !agent.menu || state.notebook.surface(id).is_none() {
            continue;
        }
        let current = of(state, id).map(|s| s.id.clone());
        let items = state.facts.sessions.iter().map(|s| {
            let (chosen, session) = (id.clone(), s.id.clone());
            MenuItem::new(crate::sidebar::model::display_name(
                s,
                &state.facts.harnesses,
            ))
            .key(view::key(id, &format!("agent.session.{}", s.id)))
            .checked(current.as_deref() == Some(s.id.as_str()))
            .on_select_tx(move |state: &mut State, tx: &mut Tx| pick(state, &chosen, &session, tx))
        });
        let none = state.facts.sessions.is_empty().then(|| {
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
