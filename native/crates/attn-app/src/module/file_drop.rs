//! Files dropped from another app on a tile that shows a module's screen.

use std::path::PathBuf;

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::system::drop_overlay;
use rune::{El, Tx};

use super::Screen;
use crate::State;
use crate::files::place::From;
use crate::machine::Machines;

/// The tile files are dragged over, when it takes them.
pub(crate) fn dragged_over(state: &State) -> Option<&TileKey> {
    state.modules.dragged_over.as_ref()
}

/// `body`, the tile at `key`, which takes a drag whose every file is of a type that `screen`
/// opens, and opens each file as `attn open` does: in the opener the person chose for its type.
pub(super) fn taken(state: &State, body: El, key: TileKey, screen: &Screen, t: &Tokens) -> El {
    let over = dragged_over(state) == Some(&key);
    let overlay =
        over.then(|| drop_overlay(format!("module.{}.drop", key.tile), "Drop to open", t));
    let (opener, hovered) = (screen.named(), key.clone());
    body.children(overlay)
        .accepts_drag(move |state: &State, paths: &[PathBuf]| {
            let openers = &state.readings.openers;
            let opens = |path: &PathBuf| {
                path.to_str()
                    .is_some_and(|path| openers.opens(&opener, path))
            };
            !paths.is_empty() && paths.iter().all(opens)
        })
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut Tx| {
            state.modules.dragged_over = over.then(|| hovered.clone());
        })
        .on_drop_files(move |state: &mut State, paths: &[PathBuf], tx: &mut Tx| {
            state.modules.dragged_over = None;
            for path in paths.iter().filter_map(|path| path.to_str()) {
                let from = From::screen(state, &key);
                let host = Machines::of(&state.facts).app_host();
                crate::markdown::links::open_path(state, host, path, from, tx);
            }
        })
}
