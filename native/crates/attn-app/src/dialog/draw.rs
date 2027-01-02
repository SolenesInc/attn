use attn_client::TileKey;
use attn_tile::Fault;
use attn_ui::Tokens;
use rune::El;

use super::{Dialog, Open, cancel};
use crate::State;
use crate::module::{self, Screen};

const DREW_NOTHING: &str = "It drew nothing, or a part of no size, so attn drew the dialog itself";

const SHIPPED: &str = "shipped";

/// A screen that failed to draw a dialog, and the version of its module.
#[derive(Clone)]
pub(crate) struct Broken {
    place: TileKey,
    version: i64,
}

fn key(screen: &str, id: u64) -> TileKey {
    TileKey {
        desktop: module::DIALOG.to_owned(),
        tile: format!("{screen}#{id}"),
    }
}

fn shipped_key(id: u64) -> TileKey {
    key(SHIPPED, id)
}

/// Whether the shipped copy draws at `place`, which belongs to no module in the home.
pub(crate) fn is_shipped(place: &TileKey) -> bool {
    place.desktop == module::DIALOG && place.tile.split('#').next() == Some(SHIPPED)
}

fn picked_key(state: &State, id: u64) -> Option<TileKey> {
    module::dialog_screen(&state.facts).map(|screen| key(&screen.named(), id))
}

/// The screen that draws the dialog `id` as it was last drawn.
pub(super) fn drawer(state: &State, id: u64) -> Option<TileKey> {
    (picked_key(state, id).into_iter())
        .chain([shipped_key(id)])
        .find(|place| state.scripts.start_at(place).is_some())
}

/// Where the open dialog's screens are drawn, and the one that failed to draw the last dialog.
pub(crate) fn keys(state: &State) -> Vec<TileKey> {
    let open = state.dialogs.open.as_ref().map(|open| open.id);
    let broken = (state.dialogs.broken.iter())
        .filter(|broken| version_at(state, &broken.place) == Some(broken.version));
    (open.into_iter())
        .flat_map(|id| picked_key(state, id).into_iter().chain([shipped_key(id)]))
        .chain(broken.map(|broken| broken.place.clone()))
        .collect()
}

fn version_at(state: &State, place: &TileKey) -> Option<i64> {
    module::running_at(state, place).map(|(_, version)| version)
}

pub(crate) fn layers(state: &State, t: &Tokens) -> Vec<El> {
    let Some(open) = &state.dialogs.open else {
        return Vec::new();
    };
    let Some(dialog) = (open.asks)(state) else {
        return Vec::new();
    };
    attn_ui::blocks::drawn_dialog(
        &format!("dialog.{}", open.id),
        dialog.title().to_owned(),
        dialog.said().to_owned(),
        panel(state, open, &dialog, t),
        cancel,
        t,
    )
}

fn panel(state: &State, open: &Open, dialog: &Dialog, t: &Tokens) -> El {
    let id = open.id;
    let draw = |screen: &Screen, place: &TileKey| {
        let subject = dialog.subject(open);
        state.scripts.give_subject(place, &subject);
        screen.draw(state, place, module::DIALOG_DRAWING, subject, t)
    };
    if let Some(screen) = module::dialog_screen(&state.facts) {
        let place = key(&screen.named(), id);
        let drawn = draw(&screen, &place);
        give_up_at_fault(state, &place);
        if state.scripts.runs(&place) {
            return drawn;
        }
    }
    draw(&module::shipped_dialog_screen(), &shipped_key(id))
}

fn give_up_at_fault(state: &State, place: &TileKey) -> bool {
    match state.scripts.fault(place) {
        None => return false,
        Some(Fault::Broke(why)) => state.scripts.give_up(place, why),
        Some(Fault::DrawsNothing) => state.scripts.give_up(place, DREW_NOTHING.to_owned()),
    }
    true
}

pub(super) fn follow(state: &mut State) -> bool {
    let open = state.dialogs.open.as_ref().map(|open| open.id);
    let Some(place) = open.and_then(|id| picked_key(state, id)) else {
        return false;
    };
    state.scripts.runs(&place) && give_up_at_fault(state, &place)
}

/// Lets go of the screens of the dialog `id`, but for one that failed, which the home goes on
/// saying until a screen draws a dialog well or its module changes.
pub(super) fn leave(state: &mut State, id: u64) {
    let picked = picked_key(state, id).filter(|place| state.scripts.has(place));
    let failed = picked
        .as_ref()
        .filter(|place| !state.scripts.runs(place))
        .and_then(|place| {
            let version = version_at(state, place)?;
            let place = place.clone();
            Some(Broken { place, version })
        });
    if let Some(before) = state.dialogs.broken.take() {
        state.scripts.forget_at(&before.place);
    }
    let keeps = failed.is_some();
    state.dialogs.broken = failed;
    if let Some(place) = picked.filter(|_| !keeps) {
        state.scripts.forget_at(&place);
    }
    state.scripts.forget_at(&shipped_key(id));
}

pub(super) fn forget(state: &mut State, id: u64) {
    if let Some(place) = picked_key(state, id) {
        state.scripts.forget_at(&place);
    }
    state.scripts.forget_at(&shipped_key(id));
}
