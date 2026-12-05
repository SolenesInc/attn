//! Reviewing what others wrote in a live note (D5, D16): the next-review key moves to the next
//! edit that waits and hands its card the keyboard; the card marks it reviewed, reverts it, or
//! opens the session that made it; holding Alt tints every author's text.

use rune::{KeyEvent, KeyPlatform, Mods, Tx};

use super::editor::attribution::card_key;
use super::model::{Draft, Open};
use super::{back_to_the_note, editor_of_mut, finder, live_docs, view};
use crate::State;
use crate::action::Action;
use crate::keymap::Binding;

/// The key held to tint every author's text, as its keycap says it.
pub(crate) fn xray_key() -> &'static str {
    match KeyPlatform::current() {
        KeyPlatform::Mac => "⌥",
        _ => "Alt",
    }
}

/// Whether `ev` is the next-review key.
pub(crate) fn is_next_key(state: &State, ev: &KeyEvent, tx: &Tx) -> bool {
    matches!(
        state.keymap.binding(&Action::NotebookNextReview),
        Some(Binding::Chord(chord)) if state.keymap.matches(&chord, ev, tx)
    )
}

/// Moves the notebook the keys act on to its next edit waiting for review.
pub(crate) fn next(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = finder::target(state) else {
        return false;
    };
    next_in(state, &view::key(&id, "editor"), tx)
}

/// Moves the editor keyed `key` to the next edit waiting for review after the caret, round to
/// the first, and gives that edit's card the keyboard. False when nothing waits.
pub(crate) fn next_in(state: &mut State, key: &str, tx: &mut Tx) -> bool {
    let Some(editor) = editor_of_mut(state, key) else {
        return false;
    };
    let attribution = &editor.attribution;
    let chosen = attribution.chosen.as_deref();
    let waiting = attribution.waiting();
    let from = editor.doc.caret;
    let next = waiting
        .iter()
        .find(|(at, id)| *at > from && chosen != Some(*id))
        .or_else(|| waiting.iter().find(|(_, id)| chosen != Some(*id)))
        .or(waiting.first())
        .map(|(at, id)| (*at, (*id).to_owned()));
    let Some((at, id)) = next else {
        return false;
    };
    editor.move_to(at, false);
    editor.focused = false;
    editor.attribution.chosen = Some(id);
    editor.attribution.dismissed = None;
    tx.scroll_into_view(format!("{key}.line.{}", editor.doc.id(at.line)));
    tx.focus_when_shown(card_key(key), true);
    state.notebook.revision += 1;
    true
}

/// Marks edit `edit` of the note the editor keyed `key` shows reviewed, and gives the keyboard
/// back to the text.
pub(crate) fn mark_reviewed(state: &mut State, key: &str, edit: &str, tx: &mut Tx) {
    live_docs::review(state, key, vec![edit.to_owned()]);
    back_to_text(state, key, tx);
}

/// Takes back edit `edit` of the note the editor keyed `key` shows, and gives the keyboard back
/// to the text.
pub(crate) fn revert(state: &mut State, key: &str, edit: &str, tx: &mut Tx) {
    live_docs::revert(state, key, edit);
    back_to_text(state, key, tx);
}

/// Closes the card of edit `edit` and gives the keyboard back to the text; the card stays closed
/// while the caret stays where it is.
pub(crate) fn close_card(state: &mut State, key: &str, edit: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        editor.attribution.dismissed = Some((edit.to_owned(), editor.doc.caret));
    }
    back_to_text(state, key, tx);
}

/// Leaves the card of the editor keyed `key` for the text, its caret where the card's edit is.
pub(crate) fn back_to_text(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        editor.attribution.chosen = None;
    }
    back_to_the_note(state, key, tx);
}

/// Shows the agent session `session`, which made an edit, and gives it the keyboard.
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
    crate::sidebar::open_agent(state, session, tx);
}

/// Alt alone held tints every author's text in each note that has any; true when a note's look
/// changed.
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
