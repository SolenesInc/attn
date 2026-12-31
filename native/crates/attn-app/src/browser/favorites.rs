//! The pages the person starred: shortcuts that every browser tile of the profile shows.

use attn_client::TileKey;
use attn_protocol::SetSettingMessage;
use rune::Tx;
use serde::{Deserialize, Serialize};

use super::host::{self, PageId, Tab};
use crate::State;

const SETTING: &str = "browser.favorites";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Favorite {
    pub url: String,
    pub name: String,
    /// The page's own title, once the person gave the favorite another name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Favorite {
    pub(super) fn page_title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }
}

pub(super) fn all(state: &State) -> Vec<Favorite> {
    (state.facts.settings.get(SETTING))
        .and_then(|stored| serde_json::from_str(stored).ok())
        .unwrap_or_default()
}

/// Whether the page the tile shows is a favorite, or `None` while it shows no web page.
pub(crate) fn shown_is_one(state: &State, page: &TileKey) -> Option<bool> {
    let known = {
        let shared = state.shared.browser.lock();
        let known = shared.pages.get(page);
        if known.is_some_and(|known| known.empty.is_some()) {
            return None;
        }
        known.map(|known| known.url.clone())
    };
    let url = known.or_else(|| super::stored_url(state, page))?;
    super::web_page(&url).then(|| all(state).iter().any(|favorite| favorite.url == url))
}

pub(crate) fn toggle_shown(state: &mut State, page: &TileKey, tx: &mut Tx) {
    let Some(open) = host::open_tabs(&PageId::Tile(page.clone())) else {
        return;
    };
    let Tab { url, title, .. } = open.shown_tab().clone();
    if !super::web_page(&url) {
        return;
    }
    let mut favorites = all(state);
    if favorites.iter().any(|favorite| favorite.url == url) {
        return remove(state, &url, tx);
    }
    let name = match title.trim() {
        "" => url.clone(),
        title => title.to_owned(),
    };
    favorites.push(Favorite {
        url,
        name,
        title: None,
    });
    store(state, &favorites, tx);
}

pub(super) fn remove(state: &mut State, url: &str, tx: &mut Tx) {
    let mut favorites = all(state);
    favorites.retain(|favorite| favorite.url != url);
    store(state, &favorites, tx);
}

/// Gives a favorite the person's own name, or its page's title again when `name` is empty.
pub(super) fn rename(state: &mut State, url: &str, name: &str, tx: &mut Tx) {
    let mut favorites = all(state);
    let Some(favorite) = favorites.iter_mut().find(|favorite| favorite.url == url) else {
        return;
    };
    let title = favorite.page_title().to_owned();
    (favorite.name, favorite.title) = if name.is_empty() || name == title {
        (title, None)
    } else {
        (name.to_owned(), Some(title))
    };
    store(state, &favorites, tx);
}

fn store(state: &mut State, favorites: &[Favorite], tx: &mut Tx) {
    if !state.facts.profile_settings_ready {
        return;
    }
    let value = match favorites {
        [] => String::new(),
        favorites => serde_json::to_string(favorites).expect("favorites are plain text"),
    };
    let profile_id = Some(state.facts.profiles.selected.clone());
    state.ask(
        move |id| SetSettingMessage {
            key: SETTING.into(),
            value,
            profile_id: profile_id.map(attn_protocol::ProfileRef::new),
            request_id: Some(id),
            ..SetSettingMessage::new()
        },
        move |state, answer, tx| {
            if let Err(why) = answer.outcome() {
                let notice = format!("Could not save favorites: {why}");
                state.window.notify(notice, tx);
            }
        },
        tx,
    );
}

pub(super) fn open(state: &mut State, page: &TileKey, url: &str, tx: &mut Tx) {
    if crate::terminal::accelerator(tx.mods()) {
        return open_behind(state, page, url, tx);
    }
    if host::open_tabs(&PageId::Tile(page.clone())).is_some() {
        super::open_link_here(state, page, url);
    } else {
        super::navigate_to(state, page, url, tx);
    }
}

pub(super) fn open_behind(state: &mut State, page: &TileKey, url: &str, tx: &mut Tx) {
    let id = PageId::Tile(page.clone());
    if host::open_tabs(&id).is_some() {
        super::with_drivers(state, page, |drivers| drivers.opens(super::By::Person));
        host::with_host(|h| {
            h.note_person_navigation(&id, url);
            h.open_tab(&id, Tab::at(url));
        });
    } else {
        super::navigate_to(state, page, url, tx);
    }
}
