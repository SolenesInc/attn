use rune::{KeyEvent, KeyPlatform, Mods, Tx};

use super::editor::Pos;
use super::editor::attribution::card_key;
use super::editor::margin::card_key as suggestion_card_key;
use super::model::{Draft, Open};
use super::{back_to_the_note, editor_of_mut, finder, live_docs, view};
use crate::State;
use crate::action::Action;
use crate::keymap::Binding;

pub(crate) fn xray_key() -> &'static str {
    match attn_ui::platform() {
        KeyPlatform::Mac => "⌥",
        _ => "Alt",
    }
}

pub(crate) fn is_next_key(state: &State, ev: &KeyEvent, tx: &Tx) -> bool {
    matches!(
        state.keymap.binding(&Action::NotebookNextReview),
        Some(Binding::Chord(chord)) if state.keymap.matches(&chord, ev, tx)
    )
}

pub(crate) fn next(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = finder::active_surface(state) else {
        return false;
    };
    next_in(state, &view::key(&id, "editor"), tx)
}

#[derive(Clone, PartialEq)]
enum Stop {
    Edit(String),
    Suggestion(String),
}

pub(crate) fn next_in(state: &mut State, key: &str, tx: &mut Tx) -> bool {
    let Some(editor) = editor_of_mut(state, key) else {
        return false;
    };
    let from = editor.doc.caret;
    let closed = match &editor.attribution.dismissed {
        Some((id, at)) if *at == from => Some(Stop::Edit(id.clone())),
        _ => None,
    };
    let current = match (&editor.attribution.chosen, &editor.margin.focused) {
        (Some(id), _) => Some(Stop::Edit(id.clone())),
        (None, Some(id)) => Some(Stop::Suggestion(id.clone())),
        (None, None) => closed,
    };
    let mut stops: Vec<(Pos, Stop)> = editor
        .attribution
        .waiting()
        .into_iter()
        .map(|(at, id)| (at, Stop::Edit(id.to_owned())))
        .chain(
            editor
                .margin
                .suggestions
                .iter()
                .map(|s| (editor.doc.pos(s.start), Stop::Suggestion(s.id.clone()))),
        )
        .collect();
    stops.sort_by_key(|(at, _)| *at);
    let next = match stops
        .iter()
        .position(|(_, stop)| current.as_ref() == Some(stop))
    {
        Some(i) => stops.get((i + 1) % stops.len()),
        None => stops.iter().find(|(at, _)| *at >= from).or(stops.first()),
    }
    .cloned();
    let Some((at, stop)) = next else {
        return false;
    };
    editor.move_to(at, false);
    editor.scroll_caret_into_box();
    editor.focused = false;
    editor.attribution.dismissed = None;
    let card = match stop {
        Stop::Edit(id) => {
            editor.attribution.chosen = Some(id);
            card_key(key)
        }
        Stop::Suggestion(id) => {
            editor.attribution.chosen = None;
            suggestion_card_key(key, &id)
        }
    };
    tx.scroll_into_view(format!("{key}.line.{}", editor.doc.id(at.line)));
    tx.focus_when_shown_and_reveal(card, true);
    state.notebook.revision += 1;
    true
}

pub(crate) fn mark_reviewed(state: &mut State, key: &str, edit: &str, tx: &mut Tx) {
    live_docs::review(state, key, vec![edit.to_owned()]);
    back_to_text(state, key, tx);
}

pub(crate) fn revert(state: &mut State, key: &str, edit: &str, tx: &mut Tx) {
    live_docs::revert(state, key, edit);
    back_to_text(state, key, tx);
}

pub(crate) fn close_card(state: &mut State, key: &str, edit: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        editor.attribution.dismissed = Some((edit.to_owned(), editor.doc.caret));
    }
    back_to_text(state, key, tx);
}

pub(crate) fn back_to_text(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        editor.attribution.chosen = None;
    }
    back_to_the_note(state, key, tx);
}

pub(crate) fn open_session(state: &mut State, session: &str, tx: &mut Tx) {
    if state.window.tile.is_some() {
        let session = session.to_owned();
        let update = move |state: &mut State, tx: &mut Tx| open_session(state, &session, tx);
        crate::desktop::to_main(state, Box::new(update));
        crate::frame::raise_main();
        return;
    }
    if state.notebook.fullscreen.is_some() {
        super::close_fullscreen(state, tx);
    }
    crate::sidebar::open_agent(state, &attn_protocol::SessionID::new(session), tx);
}

pub(crate) fn on_modifiers(state: &mut State, mods: Mods) -> bool {
    let xray = mods.alt && !(mods.cmd || mods.ctrl || mods.shift || mods.logo);
    let notebook = &mut state.notebook;
    let mut changed = false;
    for surface in notebook
        .fullscreen
        .iter_mut()
        .chain(notebook.tiles.values_mut())
    {
        if let Some(Open {
            draft: Draft::Note(editor),
            ..
        }) = surface.open_mut()
        {
            let attribution = &mut editor.attribution;
            changed |= attribution.xray != xray && !attribution.is_empty();
            attribution.xray = xray;
        }
    }
    if changed {
        notebook.revision += 1;
    }
    changed
}
