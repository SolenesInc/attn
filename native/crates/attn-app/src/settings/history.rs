use attn_ui::Tokens;
use attn_ui::blocks::{Block, List, Notice, Prose};
use attn_ui::system::{Button, ListRow, Look, Reveal, Size};
use rune::{El, Tx};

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

pub(super) fn blocks(state: &State, t: &Tokens) -> Vec<Block> {
    let profile = &state.facts.profiles.selected;
    let pages = visits::pages(state, profile).len();
    let records = tile_engine(&state.shared) == Some(TileEngine::Chromium);
    if pages == 0 && !records {
        return Vec::new();
    }
    let name = (state.facts.profiles.all.iter())
        .find(|shown| shown.id == *profile)
        .map_or("this profile", |shown| shown.name.as_str());
    let list = List::new(KEY, format!("Browser history in {name}")).heading();
    let list = if pages == 0 {
        list.empty(
            format!("{KEY}.empty"),
            format!("No page visited in {name} yet."),
            None,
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
            .on_press_tx(|state: &mut State, _: &mut Tx| clear(state))
            .build(t)
            .key(format!("{KEY}.clear"));
        list.row(
            ListRow::new(format!("{KEY}.pages"), said.clone())
                .still()
                .title(said)
                .controls([El::from(button)], Reveal::Always)
                .build(t),
        )
    };
    let mut blocks = vec![list.build(t)];
    if let Some(why) = &state.window.settings.history.refused {
        blocks.push(Notice::error(format!("{KEY}.error"), why.clone()).build(t));
    }
    blocks.push(
        Prose::hint(
            format!("{KEY}.about"),
            "The address field suggests pages you visited. They stay on this Mac. Pages an agent \
             opens are not kept, and neither are addresses that hold a sign-in code.",
        )
        .build(t),
    );
    blocks
}
