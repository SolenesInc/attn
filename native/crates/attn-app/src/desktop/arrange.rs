//! Arrange mode: one chord hands the keys to the active tile's place on the desktop. The active
//! tile shows a dashed outline, the others dim, and a hint bar lists the keys, until Esc,
//! Return, the chord again, a click on a terminal, another desktop or another window ends it.

use attn_ui::Tokens;
use attn_ui::blocks::{Foot, Inline, at_foot};
use attn_ui::system::{Type, keys_hint, words};
use rune::{El, Key, KeyEvent, Tx};

use crate::State;
use crate::shell::{Layer, View, Window};

/// The keys the hint bar lists, each with what it does.
const HINTS: &[(&str, &str)] = &[("0", "even"), ("esc", "done")];

/// Whether Arrange mode is on in this window: its layer is the window's, over the desktop it
/// started on, which the window still shows.
pub(crate) fn open(state: &State) -> bool {
    let window = &state.window;
    let arranged = window.desk.arranging.as_deref();
    window.layer == Some(Layer::Arrange)
        && window.view == View::Desktop
        && window.tile.is_none()
        && arranged.is_some()
        && arranged == state.facts.current_desktop().map(|d| d.id.as_str())
}

/// Turns Arrange mode on over the current desktop's tiles, or off.
pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if open(state) {
        end(&mut state.window);
        return;
    }
    let window = &state.window;
    let Some(desktop) = state.facts.current_desktop() else {
        return;
    };
    if window.view != View::Desktop || window.tile.is_some() || super::holds_nothing(desktop) {
        return;
    }
    state.window.desk.arranging = Some(desktop.id.clone());
    state.window.layer = Some(Layer::Arrange);
    tx.blur();
}

/// Turns Arrange mode off; whether it was on.
pub(crate) fn end(window: &mut Window) -> bool {
    let was = window.layer == Some(Layer::Arrange);
    if was {
        window.layer = None;
    }
    window.desk.arranging = None;
    was
}

/// Ends Arrange mode once the window no longer shows the desktop it arranges.
pub(crate) fn follow(state: &mut State) {
    if !open(state) {
        end(&mut state.window);
    }
}

/// A key while Arrange mode is on: Esc and Return end it, 0 equalizes the active tile's stack,
/// and every other plain key does nothing, never reaching the terminal. Chords go on to the
/// keymap, so the walk keys choose another tile and the chord ends the mode.
pub(crate) fn key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !open(state) || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
        return false;
    }
    match &ev.key {
        Key::Escape | Key::Enter => {
            end(&mut state.window);
        }
        Key::Text(typed) if typed == "0" => super::divider::equalize_stack(state, tx),
        _ => {}
    }
    true
}

/// The bar at the window's foot that names the mode and lists its keys, while it is on.
pub(crate) fn hint_bar(state: &State, t: &Tokens) -> Option<El> {
    open(state).then(|| {
        let said = HINTS
            .iter()
            .map(|(keys, what)| format!("{keys} {what}"))
            .collect::<Vec<_>>()
            .join(", ");
        let bar = Inline::loose()
            .child(words("Arrange".to_owned(), Type::Tag, t.text_primary).a11y_hidden())
            .children(
                HINTS
                    .iter()
                    .map(|(keys, what)| keys_hint([*keys], *what, t)),
            );
        at_foot(
            "arrange",
            attn_ui::Frame::panel(t)
                .draw_holding(bar)
                .key("arrange.hints")
                .role("status")
                .label(format!("Arrange mode: {said}")),
            Foot::Centre,
        )
        .inert()
    })
}
