//! The module screen that fills its window. attn draws it in a layer over the window in place of its
//! tile or its tab beside an ask, under the same key, so its script goes on.

use attn_client::TileKey;
use attn_ui::Tokens;
use rune::{Color, Cx, El, Key, KeyEvent, Tx, col};

use super::escape::{self, Last};
use crate::State;
use crate::visibility::SurfaceVisibility;

const LAYER: &str = "module.fill";

/// Whether a screen drawn at `place` can fill its window: one in a tile or beside an ask.
pub(super) fn may_fill(place: &TileKey) -> bool {
    !matches!(
        place.desktop.as_str(),
        super::SIDEBAR | super::TITLE_BAR | super::SHELF | super::CHAT | super::DIALOG
    )
}

pub(crate) fn fills(state: &State, place: &TileKey) -> bool {
    state.window.filled.as_ref() == Some(place)
}

fn is_beside_an_ask(place: &TileKey) -> bool {
    place.desktop == attn_client::ASKS_DESKTOP
}

pub(crate) fn fills_from_an_ask(state: &State) -> bool {
    state.window.filled.as_ref().is_some_and(is_beside_an_ask)
}

fn last(place: &TileKey) -> Last {
    match is_beside_an_ask(place) {
        true => Last::Ask,
        false => Last::LeaveTile,
    }
}

fn holds_keyboard(state: &State, place: &TileKey) -> bool {
    is_beside_an_ask(place)
        || state.window.tile.is_some()
        || (state.window.keyboard.as_ref())
            .is_some_and(|held| held.desktop == place.desktop && held.pane == place.tile)
}

/// Whether `place` is in the person's view with attn's keyboard, so its screen may go on filling
/// the window. A layer that works on the desktop below the screen ends it.
fn stands(state: &State, place: &TileKey) -> bool {
    holds_keyboard(state, place)
        && crate::visibility::may_go_on_filling(state, is_beside_an_ask(place))
        && !super::in_view(state, vec![place.clone()]).is_empty()
}

/// Whether the person sees the screen at `place` with nothing of attn's own over it, so it may take
/// the window and the keyboard.
fn may_start(state: &State, place: &TileKey, tx: &Tx) -> bool {
    if state.window.filled.is_some() && !fills(state, place) {
        return false;
    }
    let vis = SurfaceVisibility::of(state, tx).seen_by_the_person();
    let is_covered = match is_beside_an_ask(place) {
        true => crate::visibility::asks_covered_by_attn(state),
        false => {
            state.window.layer().is_some() || state.window.ephemeral.focus.has_covering_overlay()
        }
    };
    !is_covered && super::shown(state, &vis).contains(place)
}

/// Does what screens asked of the window, and gives it back once the screen that fills it left the
/// person's view or lost attn's keyboard.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    let was = state.window.filled.clone();
    if (state.window.filled.as_ref()).is_some_and(|place| !stands(state, place)) {
        state.window.filled = None;
    }
    for (place, on) in state.scripts.take_fills() {
        if !on {
            leave(state, &place, tx);
        } else if may_start(state, &place, tx) {
            if !holds_keyboard(state, &place) {
                crate::desktop::activate(state, &place.desktop, &place.tile, tx);
            }
            enter(state, &place, tx);
            state.window.filled = Some(place);
        }
    }
    let changed = state.window.filled != was;
    if changed {
        crate::browser::sync_focus(state, tx);
    }
    changed
}

/// Ends the filling by the screen at `place`, which keeps the keyboard. Says whether it filled the
/// window.
pub(super) fn leave(state: &mut State, place: &TileKey, tx: &mut Tx) -> bool {
    if !fills(state, place) {
        return false;
    }
    state.window.filled = None;
    enter(state, place, tx);
    true
}

fn enter(state: &mut State, place: &TileKey, tx: &mut Tx) {
    if is_beside_an_ask(place) {
        crate::asks::panel::hold_script_keys(state, place.clone());
    }
    let script = crate::scripts::key(&place.tile);
    if !tx.focus_within(&script) {
        tx.focus_when_shown_and_reveal(script, false);
    }
}

/// Puts the keyboard on the layer, outside the parts of the screen that fills the window.
pub(super) fn keep_unfocused(tx: &mut Tx) {
    tx.focus_and_reveal(LAYER, false);
}

/// Escape while a screen fills the window and nothing in the window has the focus.
pub(crate) fn escape_unfocused(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    (state.window.filled.clone())
        .is_some_and(|place| escape::step(state, &place, last(&place), ev, tx))
}

fn key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(place) = state.window.filled.clone() else {
        return false;
    };
    match ev.key {
        Key::Escape => escape::step(state, &place, last(&place), ev, tx),
        Key::Enter if tx.focused() == Some(LAYER) => {
            tx.focus_and_reveal(crate::scripts::key(&place.tile), true);
            true
        }
        _ => false,
    }
}

/// The screen that fills the window, over all of it. The window's own buttons keep a bar above it.
pub(crate) fn layer(state: &State, cx: &Cx<State>, t: &Tokens) -> Option<El> {
    let place = state.window.filled.as_ref()?;
    let params = super::params_at(state, place)?;
    let controls = cx.chrome_insets();
    let bar = match controls.leading > 0.0 || controls.trailing > 0.0 {
        true => crate::shell::TITLE_BAR_HEIGHT,
        false => controls.top,
    };
    let ends = place.clone();
    Some(
        col()
            .key(LAYER)
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(t.bg_app)
            .focusable(true)
            .no_focus_ring()
            .modal_tx(false, move |state: &mut State, tx: &mut Tx| {
                leave(state, &ends, tx);
            })
            .on_key(key)
            .child(rune::el().w_full().h(bar))
            .child(super::body(state, place.clone(), &params, last(place), t)),
    )
}

/// The ground of the tile or the tab at `place`.
fn beneath(place: &TileKey, t: &Tokens) -> Color {
    match is_beside_an_ask(place) {
        true => Color::TRANSPARENT,
        false => t.bg_tile,
    }
}

/// The ground that the screen at `place` stands on: the window's while the screen fills it.
pub(super) fn ground(state: &State, place: &TileKey, t: &Tokens) -> Color {
    match fills(state, place) {
        true => t.bg_app,
        false => beneath(place, t),
    }
}

/// What stands in the tile or the tab whose screen fills the window.
pub(super) fn stand_in(place: &TileKey, t: &Tokens) -> El {
    col().w_full().grow(1.0).min_h(0.0).fill(beneath(place, t))
}
