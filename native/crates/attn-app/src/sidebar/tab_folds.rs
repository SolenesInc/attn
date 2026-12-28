use std::collections::{BTreeMap, BTreeSet};

use attn_client::TileKey;

use crate::State;

const PREF: &str = "sidebar.folded_tabs";

/// The browser tiles of one profile whose tabs the sidebar folds away, each a desktop and a tile.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TabFolds(BTreeSet<(String, String)>);

impl TabFolds {
    pub fn has(&self, desktop: &str, tile: &str) -> bool {
        self.0.iter().any(|(d, t)| d == desktop && t == tile)
    }
}

fn read() -> BTreeMap<String, BTreeSet<(String, String)>> {
    crate::frame::pref_string(PREF)
        .and_then(|stored| serde_json::from_str(&stored).ok())
        .unwrap_or_default()
}

pub(super) fn of(state: &State) -> TabFolds {
    TabFolds(
        read()
            .remove(&state.facts.profiles.selected)
            .unwrap_or_default(),
    )
}

fn change(state: &State, edit: impl FnOnce(&mut BTreeSet<(String, String)>)) {
    let mut stored = read();
    let profile = &state.facts.profiles.selected;
    let was = stored.remove(profile).unwrap_or_default();
    let mut folds = was.clone();
    edit(&mut folds);
    if folds == was {
        return;
    }
    if !folds.is_empty() {
        stored.insert(profile.clone(), folds);
    }
    if stored.is_empty() {
        crate::frame::set_pref_string(PREF, "");
    } else if let Ok(json) = serde_json::to_string(&stored) {
        crate::frame::set_pref_string(PREF, &json);
    }
}

pub(super) fn toggle(state: &State, tile: &TileKey) {
    let tile = (tile.desktop.clone(), tile.tile.clone());
    change(state, |folds| {
        if !folds.remove(&tile) {
            folds.insert(tile);
        }
    });
}

pub(crate) fn moved(state: &State) {
    change(state, |folds| {
        let folded: Vec<&TileKey> = (state.facts.moved_tiles.iter())
            .filter(|(from, _)| folds.remove(&(from.desktop.clone(), from.tile.clone())))
            .map(|(_, to)| to)
            .collect();
        folds.extend(
            folded
                .into_iter()
                .map(|to| (to.desktop.clone(), to.tile.clone())),
        );
    });
}

/// Forgets the folds of tiles that closed: the next browser tile on a desktop takes the same id.
pub(crate) fn follow(state: &State) {
    if state.facts.connection != attn_client::Connection::Connected
        || state.facts.profiles.selected.is_empty()
    {
        return;
    }
    change(state, |folds| {
        folds.retain(|(desktop, tile)| {
            (state.facts.desktops.iter())
                .filter(|d| d.id == *desktop)
                .any(|d| d.leaves().into_iter().any(|leaf| leaf.id == *tile))
        });
    });
}
