use attn_ui::Tokens;
use rune::{El, PopupMenuRequest, Tx};
use rune_kit::Menu;

use crate::State;

const KEY: &str = "context-menu";

/// Keeps a menu that the system has no way to show, so that the window draws it.
pub(crate) fn asked(state: &mut State, menu: PopupMenuRequest, _: &mut Tx) {
    state.window.context_menu = Some(menu);
}

/// Whether the window draws a menu, which holds the focus until it closes and gives it back.
pub(crate) fn is_open(state: &State) -> bool {
    (state.window.context_menu.as_ref()).is_some_and(PopupMenuRequest::is_open)
}

pub(crate) fn layers(state: &State, t: &Tokens) -> Vec<El> {
    let mut layers = Vec::new();
    if let Some(menu) = &state.window.context_menu {
        Menu::from_popup_menu(KEY, menu, |state: &mut State, picked, tx: &mut Tx| {
            state.window.context_menu = None;
            tx.resolve_popup_menu(picked);
        })
        .build(attn_ui::kit(t), &mut layers);
    }
    layers
}
