use attn_client::TileKey;
use attn_tile::Escape;
use rune::{El, Key, KeyEvent, Tx};

use crate::State;

/// Where Escape ends once nothing in a module screen takes it.
#[derive(Clone)]
pub(super) enum Last {
    /// The tile is left, and attn's keys work on its desktop again.
    LeaveTile,
    /// The sidebar or the title bar gives the keyboard back to attn.
    GiveBack,
    /// The screen beside an ask gives the keyboard back to the question.
    Ask,
    /// A card gives the keyboard to the composer of the chat in this pane.
    Composer(std::rc::Rc<str>),
}

/// `drawn`, the screen at `place`, taking Escape in the module screen's order before attn's
/// own keys hear it. The shelf inside a title-bar screen takes it in its own order.
pub(super) fn order(drawn: El, place: TileKey, last: Last) -> El {
    drawn.chain_on_key_preview(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
        let in_the_shelf =
            place.desktop == super::TITLE_BAR && tx.focus_within(crate::desktop::SHELF_SLOT);
        ev.key == Key::Escape && !in_the_shelf && step(state, &place, last.clone(), ev, tx)
    })
}

/// Escape while the module tile holding attn's keyboard has none of its parts focused.
pub(crate) fn unfocused(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(tile) = crate::scripts::inside(state).map(str::to_owned) else {
        return false;
    };
    if super::held(state).as_ref() != Some(&tile) {
        return false;
    }
    let Some(desktop) = state.window.keyboard.as_ref().map(|k| k.desktop.clone()) else {
        return false;
    };
    step(state, &TileKey { desktop, tile }, Last::LeaveTile, ev, tx)
}

pub(super) fn step(
    state: &mut State,
    place: &TileKey,
    last: Last,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    if state.window.desk.header_pop.open.is_some() {
        crate::desktop::header_pop::close_returning_focus(state, tx);
        return true;
    }
    match state.scripts.escape(place, tx) {
        Escape::Disarmed => {}
        Escape::Field => return false,
        Escape::Keys(keys) => _ = keys.press(state, ev, tx),
        Escape::LetGo(Some(keys)) => tx.focus_and_reveal(keys, false),
        Escape::LetGo(None) if super::fill::fills(state, place) => super::fill::keep_unfocused(tx),
        Escape::LetGo(None) => match last {
            Last::LeaveTile => crate::scripts::keep_unfocused(state, tx),
            Last::GiveBack => tx.blur(),
            Last::Ask => _ = crate::asks::panel::step_out(state, tx),
            Last::Composer(pane) => tx.focus_and_reveal(crate::chat::composer_key(&pane), false),
        },
        Escape::Leave if super::fill::leave(state, place, tx) => {}
        Escape::Leave => match last {
            Last::GiveBack if state.scripts.on_a_control(place, tx) => return false,
            Last::LeaveTile => crate::scripts::leave_tile(state, tx),
            Last::GiveBack => tx.blur(),
            Last::Ask => _ = crate::asks::panel::hand_back(state, tx),
            Last::Composer(pane) => tx.focus_and_reveal(crate::chat::composer_key(&pane), false),
        },
    }
    true
}
