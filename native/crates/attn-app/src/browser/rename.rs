//! Names the person gives a pinned tab or a favorite, typed where it stands in its tile.

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::name_field;
use attn_ui::system::TextInput;
use rune::{El, Key, PointerPress, PopupItem, PopupMenu, TextEdit, Tx};

use super::host::{self, PageId};
use super::{favorites, view};
use crate::State;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Named {
    /// The pinned tab with this id.
    Tab(String),
    /// The favorite of this address, in this profile.
    Favorite { url: String, profile: String },
}

pub(super) struct Rename {
    page: TileKey,
    named: Named,
    was: String,
    edit: TextEdit,
}

impl Named {
    fn favorite(state: &State, url: &str) -> Named {
        Named::Favorite {
            url: url.to_owned(),
            profile: state.facts.profiles.selected.clone(),
        }
    }
}

pub(super) fn start(state: &mut State, page: &TileKey, named: Named, was: String, tx: &mut Tx) {
    save(state, tx);
    let mut edit = TextEdit::new(&was);
    edit.set_selection(0, was.len());
    state.browser.rename = Some(Rename {
        page: page.clone(),
        named,
        was,
        edit,
    });
    state.browser.local_revision += 1;
    tx.focus_when_shown(view::name_key(page), false);
}

fn end(state: &mut State) -> Option<Rename> {
    let rename = state.browser.rename.take()?;
    state.browser.local_revision += 1;
    Some(rename)
}

/// Saves the name being typed, if any.
pub(super) fn save(state: &mut State, tx: &mut Tx) {
    let Some(rename) = end(state) else {
        return;
    };
    let name = rename.edit.text.trim();
    if name == rename.was {
        return;
    }
    match rename.named {
        Named::Tab(id) => name_tab(&rename.page, &id, name),
        Named::Favorite { url, profile } if profile == state.facts.profiles.selected => {
            favorites::rename(state, &url, name, tx)
        }
        Named::Favorite { .. } => {}
    }
}

fn name_tab(page: &TileKey, id: &str, name: &str) {
    let page = PageId::Tile(page.clone());
    let at = host::open_tabs(&page)
        .and_then(|open| (open.tabs.iter()).position(|tab| tab.id == id && tab.pinned));
    if let Some(at) = at {
        host::with_host(|h| h.name_tab(&page, at, name));
    }
}

/// The field a tab or a favorite is renamed in, while the person renames it in this tile. Enter
/// saves, and so does leaving it for something else in attn; the window losing the keyboard does
/// neither, so the macOS emoji picker can type into it.
pub(super) fn field(state: &State, page: &TileKey, named: &Named, t: &Tokens) -> Option<El> {
    let rename = (state.browser.rename.as_ref())
        .filter(|rename| rename.page == *page && rename.named == *named)?;
    let left = (page.clone(), named.clone());
    let input = TextInput::new(&rename.edit)
        .key(view::name_key(page))
        .label("Name")
        .placeholder("Page title")
        .on_edit(|state: &mut State| {
            state.browser.local_revision += 1;
            &mut (state.browser.rename.as_mut())
                .expect("the name field shows only while renaming")
                .edit
        })
        .on_key(|state: &mut State, ev, tx: &mut Tx| {
            let composing =
                (state.browser.rename.as_ref()).is_some_and(|r| r.edit.preedit().is_some());
            if ev.key != Key::Escape || composing {
                return false;
            }
            end(state);
            tx.blur();
            true
        })
        .on_focus_change(move |state: &mut State, focused, tx| {
            let still_typed = (state.browser.rename.as_ref())
                .is_some_and(|rename| rename.page == left.0 && rename.named == left.1);
            if !focused && still_typed {
                save(state, tx);
            }
            super::sync_focus(state, tx);
        })
        .on_submit(|state: &mut State, tx: &mut Tx| {
            save(state, tx);
            tx.blur();
        });
    Some(name_field(input, t))
}

pub(super) fn tab_menu(
    page: &TileKey,
    id: &str,
    index: usize,
    was: String,
    at: PointerPress,
    tx: &mut Tx,
) {
    let popup = PopupMenu::new()
        .item(PopupItem::new("rename", "Rename"))
        .item(PopupItem::new("unpin", view::pin_label(true)));
    let (page, named) = (page.clone(), Named::Tab(id.to_owned()));
    tx.popup_menu(
        popup,
        (at.x, at.y),
        move |state: &mut State, picked, tx| match picked {
            Some("rename") => start(state, &page, named.clone(), was.clone(), tx),
            Some("unpin") => super::toggle_pin(state, &page, Some(index), tx),
            _ => {}
        },
    );
}

pub(super) fn favorite_menu(
    state: &State,
    page: &TileKey,
    url: &str,
    was: String,
    at: PointerPress,
    tx: &mut Tx,
) {
    let popup = PopupMenu::new()
        .item(PopupItem::new("rename", "Rename"))
        .item(PopupItem::new("remove", "Remove from favorites"));
    let (page, url) = (page.clone(), url.to_owned());
    let named = Named::favorite(state, &url);
    tx.popup_menu(
        popup,
        (at.x, at.y),
        move |state: &mut State, picked, tx| match picked {
            Some("rename") => start(state, &page, named.clone(), was.clone(), tx),
            Some("remove") => favorites::remove(state, &url, tx),
            _ => {}
        },
    );
}

pub(super) fn favorite_field(state: &State, page: &TileKey, url: &str, t: &Tokens) -> Option<El> {
    field(state, page, &Named::favorite(state, url), t)
}

/// Whether a tab called `name` leaves out the count its page's title starts with.
pub(crate) fn name_hides_a_count(name: &str, title: &str) -> bool {
    !name.is_empty() && starts_with_a_count(title)
}

/// Whether a page's title starts with a count in brackets, such as the unread mail in
/// `(3) Inbox`.
pub(crate) fn starts_with_a_count(title: &str) -> bool {
    let count = title
        .trim_start()
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map(|(count, _)| count.strip_suffix('+').unwrap_or(count));
    count.is_some_and(|count| {
        count.starts_with(|first: char| ('1'..='9').contains(&first))
            && count
                .chars()
                .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
    })
}
