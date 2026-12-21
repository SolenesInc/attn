use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Page, Prose, Tabs};
use rune::{El, Tx, col};
use rune_kit::TextInput;

use crate::State;

pub(crate) fn page_key(page: &TileKey) -> String {
    format!("tile.{}.page.{}", page.tile, page.desktop)
}

pub(crate) fn address_key(page: &TileKey) -> String {
    format!("tile.{}.address.{}", page.tile, page.desktop)
}

pub(crate) fn address_input(browsers: &super::Browsers, page: &TileKey, stored: &str) -> TextInput {
    let shown = browsers
        .address(page)
        .cloned()
        .unwrap_or_else(|| rune::TextEdit::new(stored));
    let (edited, submitted) = (page.clone(), page.clone());
    TextInput::new(&shown)
        .key(address_key(page))
        .label("Browser address")
        .on_edit(move |state: &mut State| state.browser.address_mut(&edited))
        .on_focus_change(|state: &mut State, focused, tx| {
            if focused {
                super::hand_keys(state, tx);
            }
        })
        .on_submit(move |state: &mut State, tx: &mut Tx| {
            super::go_to_address(state, &submitted, tx);
            tx.blur();
        })
}

pub(crate) fn page_slot(key: String) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(area_moved)
        .on_drawn_layout_tx(area_moved)
}

fn area_moved(state: &mut State, _: [f32; 4], tx: &mut Tx) {
    super::place_again(state);
    tx.live_only();
}

pub(crate) fn tabs_key(page: &TileKey) -> String {
    format!("tile.{}.tabs.{}", page.tile, page.desktop)
}

pub(crate) fn page_area(browsers: &super::Browsers, page: &TileKey, t: &Tokens) -> El {
    let area = page_slot(page_key(page));
    if super::hosts_pages() {
        return match browsers.tabs(page) {
            Some(strip) => col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(tab_strip(page, strip, t))
                .child(area),
            None => area,
        };
    }
    let key = format!("tile.{}.unavailable", page.tile);
    area.child(
        Page::new()
            .push(
                Prose::lead(
                    format!("{key}.why"),
                    "Browser tiles are not available in this app on this platform yet.",
                )
                .build(t),
            )
            .build(key, t),
    )
}

fn tab_strip(page: &TileKey, strip: &super::Tabs, t: &Tokens) -> El {
    let key = tabs_key(page);
    let mut tabs = Tabs::new(key.clone(), "Browser tabs");
    for (index, tab) in strip.tabs.iter().enumerate() {
        let name = if tab.is_empty() {
            "New tab".to_owned()
        } else if tab.title.trim().is_empty() {
            tab.url.clone()
        } else {
            tab.title.clone()
        };
        let pressed = page.clone();
        tabs = tabs.tab(
            format!("{key}.{index}"),
            name,
            index == strip.shown,
            t,
            move |state: &mut State, _: &mut Tx| super::show_tab(state, &pressed, index),
        );
    }
    tabs.build(t)
}
