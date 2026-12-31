use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{LinkBar, Notice, Page, Prose, Tab, Tabs, bar_link};
use attn_ui::system::{IconButton, IconSize, Size, TextInput, icon_button};
use rune::{El, Tx, col};

use super::rename::{self, Named};
use super::unread;
use crate::State;

pub(crate) fn page_key(page: &TileKey) -> String {
    format!("tile.{}.page.{}", page.tile, page.desktop)
}

pub(crate) fn address_key(page: &TileKey) -> String {
    format!("tile.{}.address.{}", page.tile, page.desktop)
}

pub(crate) fn address_input(state: &State, page: &TileKey, stored: &str) -> TextInput {
    let shown = state.browser.shown_address(&state.shared, page, stored);
    let (edited, submitted) = (page.clone(), page.clone());
    let (changed, pressed) = (page.clone(), page.clone());
    TextInput::new(&shown)
        .key(address_key(page))
        .label("Browser address")
        .on_edit(move |state: &mut State| state.browser.edit_address(&state.shared, &edited))
        .on_change(move |state: &mut State, _: &mut Tx| {
            super::suggestions::typed(state, &changed);
        })
        .on_key(move |state: &mut State, ev, _: &mut Tx| {
            super::suggestions::on_key(state, &pressed, ev)
        })
        .on_blur(|state: &mut State, _: &mut Tx| super::suggestions::close(state))
        .on_focus_change(|state: &mut State, focused, tx| {
            if focused {
                super::sync_focus(state, tx);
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

pub(super) fn name_key(page: &TileKey) -> String {
    format!("tile.{}.name.{}", page.tile, page.desktop)
}

/// What the pointer over a tab or a favorite shows: the page's own title and its address.
fn page_help(title: &str, url: &str) -> String {
    match title.trim() {
        "" => url.to_owned(),
        title => format!("{title}\n{url}"),
    }
}

pub(crate) fn page_area(state: &State, page: &TileKey, t: &Tokens) -> El {
    let area = page_slot(page_key(page));
    if super::hosts_pages() {
        let strip = (state.shared.browser.lock().tabs.get(page)).cloned();
        return col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .children(favorites_bar(state, page, t))
            .children(strip.map(|strip| tab_strip(state, page, &strip, t)))
            .children(fallback_notice(state, page, t))
            .children(super::stuck::offer(state, page, t))
            .children(super::permissions::notices(state, page, t))
            .children(super::adding::bar(state, page, t))
            .child(area.children(super::find::bar(state, page, t)))
            .children(super::permissions::in_use(state, page, t))
            .children(super::downloads::shelf(state, page, t))
            .children(super::suggestions::list(state, page, t));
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

/// Says why the tile runs on WebKit though the person turned Chromium on. Each engine keeps its own
/// sign-ins, so the switch looks like being signed out.
fn fallback_notice(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    if !attn_client::setting::on(&state.facts.settings, super::CHROMIUM) {
        return None;
    }
    let why = super::tile_engine(&state.shared)?.why_not_chromium()?;
    let said = format!("{why} Your Chromium sign-ins are kept, but do not work here.");
    let key = format!("tile.{}.engine.{}", page.tile, page.desktop);
    Some(attn_ui::finder::notices(vec![
        Notice::warn(key, said).build(t),
    ]))
}

pub(crate) fn pin_label(pinned: bool) -> &'static str {
    if pinned { "Unpin tab" } else { "Pin tab" }
}

fn pin_button(
    key: String,
    label: &str,
    pinned: bool,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> IconButton {
    let ink = if pinned { t.accent } else { t.text_muted };
    icon_button(key, label, &attn_ui::icon::PIN, IconSize::Small)
        .size(Size::Small)
        .ink(ink)
        .on_press(press)
}

fn favorites_bar(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let favorites = super::favorites::all(state);
    if favorites.is_empty() {
        return None;
    }
    let key = format!("tile.{}.favorites.{}", page.tile, page.desktop);
    let bar = LinkBar::new(key.clone(), "Favorites");
    let bar = (favorites.into_iter().enumerate()).fold(bar, |bar, (index, favorite)| {
        if let Some(field) = rename::favorite_field(state, page, &favorite.url, t) {
            return bar.push(field);
        }
        let link_key = format!("{key}.{index}");
        let help = page_help(favorite.page_title(), &favorite.url);
        let (shown, behind, menu) = (page.clone(), page.clone(), page.clone());
        let (url, aside, removed) = (
            favorite.url.clone(),
            favorite.url.clone(),
            favorite.url.clone(),
        );
        let remove = favorite.title.is_none().then(|| {
            icon_button(
                format!("{link_key}.remove"),
                format!("Remove {} from favorites", favorite.name),
                attn_ui::glyph::TIMES,
                IconSize::Small,
            )
            .size(Size::Small)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::favorites::remove(state, &removed, tx)
            })
        });
        let link = bar_link(link_key, favorite.name.clone(), remove, t)
            .help(help)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                rename::save(state, tx);
                super::favorites::open(state, &shown, &url, tx)
            })
            .on_middle_press(move |state: &mut State, tx: &mut Tx| {
                super::favorites::open_behind(state, &behind, &aside, tx)
            })
            .on_secondary_press(move |state: &mut State, at, tx| {
                let name = favorite.name.clone();
                rename::favorite_menu(state, &menu, &favorite.url, name, at, tx)
            });
        bar.push(link)
    });
    Some(bar.build(t))
}

fn tab_strip(state: &State, page: &TileKey, strip: &super::Tabs, t: &Tokens) -> El {
    let key = tabs_key(page);
    let mut tabs = Tabs::new(key.clone(), "Browser tabs");
    for (index, tab) in strip.tabs.iter().enumerate() {
        let id = Named::Tab(tab.id.clone());
        let field = (tab.pinned)
            .then(|| rename::field(state, page, &id, t))
            .flatten();
        if let Some(field) = field {
            tabs = tabs.push(field);
            continue;
        }
        let named = !tab.name.is_empty();
        let name = if named {
            tab.name.clone()
        } else if tab.is_empty() {
            "New tab".to_owned()
        } else if tab.title.trim().is_empty() {
            tab.url.clone()
        } else {
            tab.title.clone()
        };
        let (pressed, toggled) = (page.clone(), page.clone());
        let tab_key = format!("{key}.{index}");
        let shown = index == strip.shown;
        let pin = (!named && (tab.pinned || (shown && !tab.is_empty()))).then(|| {
            pin_button(
                format!("{tab_key}.pin"),
                pin_label(tab.pinned),
                tab.pinned,
                t,
                move |state, tx| super::toggle_pin(state, &toggled, Some(index), tx),
            )
        });
        let close = (!tab.pinned).then(|| {
            let (closed, id) = (page.clone(), tab.id.clone());
            icon_button(
                format!("{tab_key}.close"),
                format!("Close tab {name}"),
                attn_ui::glyph::TIMES,
                IconSize::Small,
            )
            .size(Size::Small)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::close_tab(state, &closed, &id, tx)
            })
        });
        let (middle, middle_id) = (page.clone(), tab.id.clone());
        let unread = (tab.pinned)
            .then(|| unread::in_tab(state, page, &tab.id))
            .flatten();
        let mut drawn = Tab::new(tab_key, name.clone())
            .shown(shown)
            .control(pin)
            .close(close)
            .corner_pin(named)
            .unread(unread)
            .build(t)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                rename::save(state, tx);
                super::show_tab(state, &pressed, index)
            })
            .on_middle_press(move |state: &mut State, tx: &mut Tx| {
                super::close_tab(state, &middle, &middle_id, tx)
            });
        if !tab.is_empty() {
            drawn = drawn.help(page_help(&tab.title, &tab.url));
        }
        if tab.pinned {
            let (menu, twice) = (page.clone(), page.clone());
            let (id, was) = (tab.id.clone(), name.clone());
            let twice_id = id.clone();
            drawn = drawn
                .on_secondary_press(move |_: &mut State, at, tx| {
                    rename::tab_menu(&menu, &id, index, was.clone(), at, tx)
                })
                .on_double_press(move |state: &mut State, tx: &mut Tx| {
                    let named = Named::Tab(twice_id.clone());
                    rename::start(state, &twice, named, name.clone(), tx)
                });
        }
        tabs = tabs.push(drawn);
    }
    tabs.build(t)
}
