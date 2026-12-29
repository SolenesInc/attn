use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::browser::profile_name;
use crate::State;
use crate::browser::{TileEngine, tile_engine, visits};

const KEY: &str = "settings.chromium.history";

/// Why the last history was not cleared.
#[derive(Default)]
pub(crate) struct History {
    refused: Option<String>,
}

fn clear(state: &mut State) {
    let profile = state.facts.profiles.selected.clone();
    state.window.settings.history.refused = visits::clear(state, &profile).err();
}

pub(super) fn group(state: &State, t: &Tokens) -> Option<Block> {
    let pages = visits::pages(state, &state.facts.profiles.selected).len();
    let records = tile_engine(&state.shared) == Some(TileEngine::Chromium);
    if pages == 0 && !records {
        return None;
    }
    let name = profile_name(state);
    let row = if pages == 0 {
        SettingItem::empty(
            format!("{KEY}.empty"),
            format!("No page visited in {name} yet."),
        )
    } else {
        let said = if pages == 1 {
            "1 page".to_owned()
        } else {
            format!("{pages} pages")
        };
        let button = Button::new("Clear History")
            .look(Look::Danger)
            .size(Size::Compact)
            .on_press(|state: &mut State, _: &mut Tx| clear(state))
            .build(t)
            .key(format!("{KEY}.clear"));
        SettingItem::item(format!("{KEY}.pages"), said).actions([El::from(button)])
    };
    let refused = (state.window.settings.history.refused.as_ref())
        .map(|why| Notice::error(format!("{KEY}.error"), why.clone()).build(t));
    Some(
        SettingGroup::new(KEY, "History")
            .aside(format!("in {name}"))
            .description(
                "The address field suggests pages you visited. They stay on this Mac. Pages an \
                 agent opens are not kept, and neither are addresses that hold a sign-in code.",
            )
            .row(row.under_blocks(refused))
            .build(t),
    )
}
