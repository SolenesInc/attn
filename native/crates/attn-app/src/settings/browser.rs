use std::collections::BTreeSet;

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, Prose, SettingGroup, SettingItem};
use attn_ui::system::{Button, Size};
use rune::Tx;

use super::controls::feature_row;
use super::{chrome, extensions, history, permissions};
use crate::browser::{CHROMIUM, TileEngine, tile_engine};
use crate::{State, setting};

const SHOWN_AT_FIRST: usize = 5;

/// The lists of the page the person asked to see whole, by their keys.
#[derive(Default)]
pub(crate) struct Whole(BTreeSet<&'static str>);

impl Whole {
    pub(super) fn show(&mut self, list: &'static str) {
        self.0.insert(list);
    }

    fn toggle(&mut self, list: &'static str) {
        if !self.0.remove(list) {
            self.0.insert(list);
        }
    }
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let on = setting::on(&state.facts.settings, CHROMIUM);
    let tiles = tile_engine(&state.shared);
    let mut page = vec![engine(state, on, tiles.as_ref(), t)];
    if on && tiles == Some(TileEngine::Chromium) {
        page.extend(chrome::group(state, t));
        page.push(extensions::group(state, t));
        page.push(permissions::group(state, t));
    }
    page.extend(history::group(state, t));
    page
}

fn engine(state: &State, on: bool, tiles: Option<&TileEngine>, t: &Tokens) -> Block {
    let key = "settings.chromium.engine";
    let info = |said: &str| Some(Notice::info(key, said.to_owned()).build(t));
    let why_not = tiles.and_then(TileEngine::why_not_chromium);
    let notice = match (on, tiles) {
        (_, None) => info("Browser tiles run only in attn's Mac app."),
        (_, Some(TileEngine::NoEngine)) => why_not.and_then(|why| info(&why)),
        (true, Some(TileEngine::Chromium)) => info("Browser tiles run on Chromium."),
        (true, Some(TileEngine::WebKit)) => {
            info("Browser tiles run on Chromium when attn next starts.")
        }
        (false, Some(TileEngine::Chromium)) => {
            info("Browser tiles go back to WebKit when attn next starts.")
        }
        (true, Some(_)) => why_not.map(|why| Notice::error(key, why).build(t)),
        (false, Some(_)) => None,
    };
    let adds = match (on, tiles) {
        (_, None | Some(TileEngine::NoEngine)) => false,
        (true, tiles) => tiles == Some(&TileEngine::WebKit),
        (false, _) => true,
    };
    let adds = adds.then(|| Prose::hint("settings.chromium.adds", what_chromium_adds()).build(t));
    SettingGroup::new("settings.block.browser-engine", "Engine")
        .row(feature_row(state, CHROMIUM, t).under_blocks(adds.into_iter().chain(notice)))
        .build(t)
}

fn what_chromium_adds() -> String {
    let logins = if crate::browser::chrome::offered() {
        " You can copy your logins from Google Chrome."
    } else {
        ""
    };
    format!(
        "Chromium adds Chrome extensions, sites that use your camera or microphone, downloads, \
         developer tools, and suggestions from your history. It keeps its own sign-ins, apart \
         from WebKit's.{logins}"
    )
}

pub(crate) fn profile_name(state: &State) -> &str {
    let profile = &state.facts.profiles.selected;
    (state.facts.profiles.all.iter())
        .find(|shown| shown.id.as_str() == *profile)
        .map_or("this profile", |shown| shown.name.as_str())
}

/// The first of `rows`, and a button that shows them all, for a list that would fill the page.
pub(super) fn shortened(
    state: &State,
    list: &'static str,
    mut rows: Vec<SettingItem>,
    t: &Tokens,
) -> Vec<SettingItem> {
    let count = rows.len();
    if count <= SHOWN_AT_FIRST + 1 {
        return rows;
    }
    let whole = state.window.settings.whole.0.contains(list);
    let (said, label) = if whole {
        (format!("All {count} shown"), "Show fewer".to_owned())
    } else {
        rows.truncate(SHOWN_AT_FIRST);
        (
            format!("{} more", count - SHOWN_AT_FIRST),
            format!("Show all {count}"),
        )
    };
    let button = Button::new(label)
        .size(Size::Compact)
        .on_press(move |state: &mut State, _: &mut Tx| state.window.settings.whole.toggle(list))
        .build(t)
        .key(format!("{list}.all"));
    rows.push(SettingItem::empty(format!("{list}.more"), said).actions([button.into()]));
    rows
}
