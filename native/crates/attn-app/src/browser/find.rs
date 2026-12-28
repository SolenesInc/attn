//! The find field over a browser tile's page. Each tab has its own, in the window that shows the
//! tile.

use std::collections::HashMap;

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::TerminalBar;
use attn_ui::system::TextInput;
use rune::{El, Key, KeyEvent, TextEdit, Tx};

use super::host::{self, Found, Seek};
use super::{PageId, TILE_ID, has_tile, popped_out, tile_in_front, tile_with_keys};
use crate::State;

const FIELD_W: f32 = 160.0;

#[derive(Default)]
pub(super) struct Finds {
    by_tab: HashMap<(TileKey, String), Finding>,
    /// Where the open field is drawn in the window.
    area: Option<(TileKey, [f32; 4])>,
}

#[derive(Default)]
struct Finding {
    query: TextEdit,
    sought: String,
    open: bool,
    reloading: bool,
    found: Option<Found>,
}

impl Finding {
    fn said(&self) -> String {
        match self.found {
            Some(Found { count: 0, .. }) => "No matches".into(),
            Some(Found {
                count,
                more,
                current,
            }) => {
                let count = format!("{count}{}", if more { "+" } else { "" });
                match current {
                    Some(current) => format!("{current} of {count}"),
                    None if count == "1" => "1 match".into(),
                    None => format!("{count} matches"),
                }
            }
            None => String::new(),
        }
    }
}

fn shown_tab(page: &TileKey) -> Option<String> {
    let open = host::open_tabs(&PageId::Tile(page.clone()))?;
    let tab = open.shown_tab();
    (!tab.is_empty()).then(|| tab.id.clone())
}

fn shown<'a>(state: &'a State, page: &TileKey) -> Option<(String, &'a Finding)> {
    let finds = &state.browser.finds.by_tab;
    if finds.is_empty() {
        return None;
    }
    let tab = shown_tab(page)?;
    let finding = finds.get(&(page.clone(), tab.clone()))?;
    finding.open.then_some((tab, finding))
}

pub(crate) fn is_open(state: &State, page: &TileKey) -> bool {
    shown(state, page).is_some()
}

pub(crate) fn can_open(state: &State, page: &TileKey) -> bool {
    has_tile(state, page) && shown_tab(page).is_some()
}

/// Runs `update` in the window that shows the tile, as only the main window hears its page.
pub(super) fn in_its_window(
    state: &mut State,
    page: &TileKey,
    tx: &mut Tx,
    update: impl FnOnce(&mut State, &mut Tx) -> bool + Send + 'static,
) -> bool {
    if popped_out(state, page) {
        state
            .shared
            .notify_window(&page.desktop, &page.tile, Box::new(update));
        return false;
    }
    update(state, tx)
}

/// Opens the field in the browser tile with the keyboard, else in the one in front.
pub(crate) fn open_in_front(state: &mut State, tx: &mut Tx) -> bool {
    if let Some(page) = tile_with_keys(state, tx) {
        return open(state, &page, tx);
    }
    if open_popped_out(state) {
        return true;
    }
    let Some(page) = tile_in_front(state) else {
        return false;
    };
    if !can_open(state, &page) {
        return false;
    }
    super::show_page(state, &page, tx);
    open(state, &page, tx)
}

fn open_popped_out(state: &State) -> bool {
    let Some(desktop) = state.facts.current_desktop() else {
        return false;
    };
    let page = TileKey {
        desktop: desktop.id.clone(),
        tile: TILE_ID.into(),
    };
    let there = page.clone();
    state.window.desk.windows.focus_window(
        &page.desktop,
        &page.tile,
        Box::new(move |state, tx| {
            open(state, &there, tx);
        }),
    )
}

pub(crate) fn open(state: &mut State, page: &TileKey, tx: &mut Tx) -> bool {
    if !can_open(state, page) {
        return false;
    }
    let Some(open) = host::open_tabs(&PageId::Tile(page.clone())) else {
        return false;
    };
    let tab = open.shown_tab().id.clone();
    let finds = &mut state.browser.finds.by_tab;
    finds.retain(|(of, id), _| of != page || open.tabs.iter().any(|tab| tab.id == *id));
    let finding = finds.entry((page.clone(), tab.clone())).or_default();
    let opened = !std::mem::replace(&mut finding.open, true);
    let end = finding.query.text.len();
    finding.query.set_selection(0, end);
    finding.query.focused = true;
    host::set_finding(&PageId::Tile(page.clone()), &tab, true);
    state.browser.local_revision += 1;
    tx.focus_when_shown(field_key(page, &tab), false);
    if opened {
        seek(state, page, &tab, Seek::New);
    }
    true
}

fn seek(state: &mut State, page: &TileKey, tab: &str, seek: Seek) {
    let key = (page.clone(), tab.to_owned());
    let Some(finding) = state.browser.finds.by_tab.get_mut(&key) else {
        return;
    };
    let query = finding.query.text.clone();
    let seek = if query == finding.sought {
        seek
    } else {
        Seek::New
    };
    finding.sought.clone_from(&query);
    let id = PageId::Tile(page.clone());
    if query.is_empty() {
        finding.found = None;
        host::with_host(|h| h.stop_finding(&id, tab));
    } else {
        host::with_host(|h| h.find(&id, tab, &query, seek));
    }
    state.browser.local_revision += 1;
}

fn edited(state: &mut State, page: &TileKey, tab: &str) {
    let key = (page.clone(), tab.to_owned());
    let settled = (state.browser.finds.by_tab.get(&key)).is_some_and(|finding| {
        !finding.query.is_composing() && finding.query.text != finding.sought
    });
    if settled {
        seek(state, page, tab, Seek::New);
    }
}

pub(crate) fn step_with_keys(state: &mut State, toward: Seek, tx: &Tx) -> bool {
    let Some(page) = tile_with_keys(state, tx) else {
        return false;
    };
    step(state, &page, toward)
}

fn step(state: &mut State, page: &TileKey, toward: Seek) -> bool {
    let Some((tab, _)) = shown(state, page) else {
        return false;
    };
    seek(state, page, &tab, toward);
    true
}

pub(super) fn found(state: &mut State, page: &TileKey, tab: &str, found: Found) -> bool {
    let key = (page.clone(), tab.to_owned());
    let Some(finding) = (state.browser.finds.by_tab.get_mut(&key))
        .filter(|finding| finding.open && !finding.sought.is_empty())
    else {
        return false;
    };
    if finding.found.replace(found) == Some(found) {
        return false;
    }
    state.browser.local_revision += 1;
    true
}

/// Another page closes the field, as in Chrome. A reload keeps it, and [`search_again`] follows.
pub(super) fn new_document(
    state: &mut State,
    page: &TileKey,
    tab: &str,
    reload: bool,
    tx: &mut Tx,
) -> bool {
    let key = (page.clone(), tab.to_owned());
    let Some(finding) = (state.browser.finds.by_tab.get_mut(&key)).filter(|finding| finding.open)
    else {
        return false;
    };
    if !reload {
        close(state, page, tab, tx);
        return true;
    }
    finding.found = None;
    finding.reloading = true;
    let id = PageId::Tile(page.clone());
    host::with_host(|h| h.stop_finding(&id, tab));
    state.browser.local_revision += 1;
    true
}

pub(super) fn search_again(state: &mut State, page: &TileKey, tab: &str) -> bool {
    let key = (page.clone(), tab.to_owned());
    let again = (state.browser.finds.by_tab.get_mut(&key)).is_some_and(|finding| {
        std::mem::take(&mut finding.reloading) && finding.open && !finding.sought.is_empty()
    });
    if again {
        seek(state, page, tab, Seek::New);
    }
    again
}

fn close(state: &mut State, page: &TileKey, tab: &str, tx: &mut Tx) {
    let had_keys = tx.focused() == Some(&field_key(page, tab));
    end(state, page, tab);
    if had_keys {
        crate::desktop::give_keyboard(state, &page.desktop, &page.tile, tx);
    }
}

fn end(state: &mut State, page: &TileKey, tab: &str) {
    let key = (page.clone(), tab.to_owned());
    if let Some(finding) = state.browser.finds.by_tab.get_mut(&key) {
        finding.open = false;
        finding.reloading = false;
        finding.found = None;
        finding.query.focused = false;
    }
    let id = PageId::Tile(page.clone());
    host::set_finding(&id, tab, false);
    host::with_host(|h| h.stop_finding(&id, tab));
    state.browser.local_revision += 1;
    super::place_again(state);
}

/// Closes the tile's fields in this window, which no longer shows it.
pub(super) fn leave(state: &mut State, page: &TileKey) {
    let open: Vec<String> = (state.browser.finds.by_tab.iter())
        .filter(|((of, _), finding)| of == page && finding.open)
        .map(|((_, tab), _)| tab.clone())
        .collect();
    for tab in open {
        end(state, page, &tab);
    }
}

/// Takes the marks off a page whose window closed with its fields.
pub(super) fn unmark(page: &PageId) {
    for tab in host::finding_tabs(page) {
        host::set_finding(page, &tab, false);
        host::with_host(|h| h.stop_finding(page, &tab));
    }
}

pub(super) fn forget(state: &mut State, page: &TileKey) {
    (state.browser.finds.by_tab).retain(|(of, _), _| of != page);
    let id = PageId::Tile(page.clone());
    for tab in host::finding_tabs(&id) {
        host::set_finding(&id, &tab, false);
    }
}

/// Where the web page lets attn's field show through.
pub(super) fn area(state: &State, page: &TileKey) -> Option<[f32; 4]> {
    let (of, area) = state.browser.finds.area.as_ref()?;
    (of == page && is_open(state, page)).then_some(*area)
}

fn bar_key(page: &TileKey) -> String {
    format!("tile.{}.find.{}", page.tile, page.desktop)
}

fn field_key(page: &TileKey, tab: &str) -> String {
    format!("{}.{tab}", bar_key(page))
}

pub(super) fn bar(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let (tab, finding) = shown(state, page)?;
    let key = bar_key(page);
    let of = (page.clone(), tab.clone());
    let (changed, pressed) = (of.clone(), of.clone());
    let field = TextInput::new(&finding.query)
        .key(field_key(page, &tab))
        .label("Find in page")
        .placeholder("Find")
        .on_edit(move |state: &mut State| {
            state.browser.local_revision += 1;
            &mut (state.browser.finds.by_tab.entry(of.clone()).or_default()).query
        })
        .on_change(move |state: &mut State, _: &mut Tx| edited(state, &changed.0, &changed.1))
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            on_key(state, &pressed.0, &pressed.1, ev, tx)
        })
        .on_focus_change(|state: &mut State, focused, tx| {
            if focused {
                super::sync_focus(state, tx);
            }
        });
    let stepper = |part: &str, glyph: &'static str, label: &str, toward: Seek| {
        let (page, field) = (page.clone(), field_key(page, &tab));
        TerminalBar::button(format!("{key}.{part}"), label, glyph, false)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                step(state, &page, toward);
                tx.focus(field.clone(), false);
            })
            .build(t)
    };
    let (closes, drawn) = (page.clone(), page.clone());
    let bar = TerminalBar::new(key.clone())
        .field(field, FIELD_W, t)
        .count(format!("{key}.count"), finding.said(), t)
        .push(stepper(
            "prev",
            attn_ui::glyph::PREVIOUS,
            "Previous match",
            Seek::Previous,
        ))
        .push(stepper(
            "next",
            attn_ui::glyph::NEXT,
            "Next match",
            Seek::Next,
        ))
        .push(
            TerminalBar::button(
                format!("{key}.close"),
                "Close find",
                attn_ui::glyph::TIMES,
                false,
            )
            .on_press(move |state: &mut State, tx: &mut Tx| {
                end(state, &closes, &tab);
                crate::desktop::give_keyboard(state, &closes.desktop, &closes.tile, tx);
            })
            .build(t),
        )
        .build(t)
        .on_drawn_layout_tx(move |state: &mut State, area, tx| {
            state.browser.finds.area = Some((drawn.clone(), area));
            super::place_again(state);
            tx.live_only();
        });
    Some(TerminalBar::corner(vec![bar]))
}

fn on_key(state: &mut State, page: &TileKey, tab: &str, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let key = (page.clone(), tab.to_owned());
    if (state.browser.finds.by_tab.get(&key)).is_some_and(|finding| finding.query.is_composing()) {
        return false;
    }
    match ev.key {
        Key::Escape => close(state, page, tab, tx),
        Key::Enter if ev.mods.shift => seek(state, page, tab, Seek::Previous),
        Key::Enter => seek(state, page, tab, Seek::Next),
        _ => return false,
    }
    true
}
