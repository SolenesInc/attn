use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice};
use attn_ui::system::{IconSize, icon_button};
use rune::El;

use crate::State;

/// The notice above the screen drawn at `place` under `name`, for what the running script raised.
pub(super) fn notices(state: &State, place: &TileKey, name: &str, t: &Tokens) -> Vec<Block> {
    script(state, place, name, t).into_iter().collect()
}

pub(super) fn module(state: &State, module: &str, name: &str, t: &Tokens) -> Option<Block> {
    let (first, others) = (state.facts.module_problems.get(module)?).split_first()?;
    let said = match others.len() {
        0 => first.text.clone(),
        others => format!("{} +{others}", first.text),
    };
    let key = format!("tile.{name}.module.problem");
    Some(Notice::warn(key, said).build(t))
}

fn script(state: &State, place: &TileKey, name: &str, t: &Tokens) -> Option<Block> {
    let raised = state.scripts.raised(place)?;
    let key = format!("tile.{name}.module.script");
    let said = raised.text.lines().next().unwrap_or_default().to_owned();
    let notice = Notice::error(key.clone(), said);
    let notice = match raised.closes {
        true => notice.action(close(&key, place, t)),
        false => notice,
    };
    Some(notice.build(t))
}

/// The button that takes the script's notice away until the script raises an error again.
fn close(key: &str, place: &TileKey, t: &Tokens) -> El {
    let place = place.clone();
    icon_button(
        format!("{key}.dismiss"),
        "Dismiss the script's error",
        attn_ui::glyph::TIMES,
        IconSize::Regular,
    )
    .on_press(move |state: &mut State| state.scripts.close_raised(&place))
    .build(t)
    .into()
}
