use attn_client::TileKey;
use attn_tile::TileKeys;
use rune::{ClipboardImage, El, Tx};

use crate::State;
use crate::scripts;

/// `drawn` with the input method on while the keyboard is in its screen and one of the screen's
/// `ui.keys` hears text.
pub(super) fn composing(state: &State, drawn: El, key: &TileKey) -> El {
    let hears = scripts::inside(state) == Some(key.tile.as_str())
        && (state.scripts.keys(key).iter()).any(TileKeys::hear_text);
    if hears { drawn.ime_cursor() } else { drawn }
}

fn place(state: &State, tx: &Tx) -> Option<TileKey> {
    scripts::with_keyboard(state).filter(|place| tx.focus_within(&scripts::key(&place.tile)))
}

pub(crate) fn text(state: &mut State, text: &str, paste: bool, tx: &mut Tx) -> bool {
    let Some(place) = place(state, tx).filter(|_| !text.is_empty()) else {
        return false;
    };
    let keys = state.scripts.keys(&place);
    keys.iter().any(|keys| keys.text(state, text, paste, tx))
}

pub(crate) fn picture(state: &mut State, image: &ClipboardImage, tx: &mut Tx) -> bool {
    let Some(place) = place(state, tx) else {
        return false;
    };
    let keys = state.scripts.keys(&place);
    let Some(keys) = keys.iter().find(|keys| keys.hear_paste()) else {
        return false;
    };
    let pasted = super::pasted(state, &place, image, tx);
    keys.paste(state, pasted, tx)
}
